#![deny(warnings)]
//! 节点级沙箱上下文与命令构造辅助（支持 OS Seatbelt/Landlock、Docker 容器与直通模式）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use flow_protocol::{SandboxDriver, SandboxMode, SandboxSpec};
use tokio::process::Command;
use uuid::Uuid;
use zhuye_sandbox::{OsSandbox, OsSandboxStatus};

use crate::NodeError;

/// 已解析并就绪的节点沙箱运行时视图。
#[derive(Debug, Clone)]
pub struct ActiveSandbox {
    /// 持久化沙盒记录 ID（单测直跑时可为 `None`）。
    pub sandbox_id: Option<Uuid>,
    /// 沙盒逻辑键名。
    pub key: String,
    /// 生命周期模式（`ephemeral` 即用即销毁 / `persistent` 常驻）。
    pub mode: SandboxMode,
    /// 实际生效的隔离驱动。
    pub driver: SandboxDriver,
    /// 宿主/Worker 侧工作区绝对路径。
    pub workspace_dir: PathBuf,
    /// Docker 容器名称（仅 `driver == Docker` 时存在）。
    pub container_name: Option<String>,
    /// Docker 镜像名（仅 `driver == Docker` 时存在）。
    pub image: Option<String>,
    /// 允许访问的网络域名列表。
    pub allowed_domains: Vec<String>,
}

impl ActiveSandbox {
    /// 从工作流 [`SandboxSpec`] 与工作区路径构造默认沙箱上下文（供离线节点测试与直连调用）。
    pub fn from_spec(spec: &SandboxSpec, workspace_dir: &Path) -> Self {
        let parsed = spec.resolved_driver().unwrap_or(SandboxDriver::OsSandbox);
        let effective = match parsed {
            SandboxDriver::Auto => SandboxDriver::OsSandbox,
            other => other,
        };
        Self {
            sandbox_id: None,
            key: spec
                .sandbox_ref
                .clone()
                .unwrap_or_else(|| "inline".to_string()),
            mode: spec.mode,
            driver: effective,
            workspace_dir: workspace_dir.to_path_buf(),
            container_name: None,
            image: spec.image.clone(),
            allowed_domains: spec.allowed_domains.clone(),
        }
    }

    /// 判定当前沙箱是否应使用容器（Docker / gVisor）执行。
    pub fn uses_docker(&self) -> bool {
        matches!(self.driver, SandboxDriver::Docker | SandboxDriver::Gvisor)
            && self.container_name.is_some()
    }

    /// 将节点级 [`flow_protocol::SandboxOverridePatch`] 合并到当前沙箱上下文与运行期环境变量。
    pub fn apply_override(
        &self,
        patch: &flow_protocol::SandboxOverridePatch,
        base_env: &BTreeMap<String, String>,
    ) -> (Self, BTreeMap<String, String>) {
        let mut next = self.clone();
        if let Some(domains) = &patch.allowed_domains {
            next.allowed_domains = domains.clone();
        }
        let mut env = base_env.clone();
        for (k, v) in &patch.env.plain {
            env.insert(k.clone(), v.clone());
        }
        for (env_key, cred_name) in &patch.env.secret_refs {
            if let Some(secret_val) = base_env.get(cred_name) {
                env.insert(env_key.clone(), secret_val.clone());
            }
        }
        (next, env)
    }

    /// 构建本沙箱待执行的子进程 [`Command`]（driver 分派收口点）。
    ///
    /// 新增沙箱驱动时在此 match 中追加一个分支即可，调用方不再感知 driver 差异。
    /// 返回 `(命令, 待清理的 Seatbelt 策略文件路径)`。
    pub fn build_exec_command(
        &self,
        command: &str,
        workspace_dir: &Path,
        scratch_dir: &Path,
        extra_env: &BTreeMap<String, String>,
        route_file_env: &str,
    ) -> Result<(Command, Option<PathBuf>), NodeError> {
        if self.uses_docker() {
            let cname = self.container_name.as_deref().unwrap_or_default();
            let env_path = write_sync_docker_env_file(
                scratch_dir,
                &[("ZHUYE_FLOW_ROUTE_FILE", route_file_env)],
                extra_env,
            )
            .map_err(NodeError::Io)?;
            let mut cmd = Command::new("docker");
            cmd.args(["exec", "-i", "-w", "/workspace", "--env-file"])
                .arg(&env_path)
                .arg(cname)
                .args(["sh", "-c", command]);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            return Ok((cmd, Some(env_path)));
        }

        if self.driver == SandboxDriver::Passthrough {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", command])
                .current_dir(workspace_dir)
                .env("ZHUYE_FLOW_ROUTE_FILE", route_file_env)
                .envs(extra_env)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            return Ok((cmd, None));
        }

        let allow_unfiltered = matches!(
            std::env::var("ZHUYE_FLOW_ALLOW_UNFILTERED_OS_NETWORK").as_deref(),
            Ok("1") | Ok("true") | Ok("TRUE")
        );
        if !self.allowed_domains.is_empty() && !allow_unfiltered {
            return Err(NodeError::Execution(
                "OS 沙箱不支持按域名白名单过滤出站流量；请切换为 driver = \"docker\" 以启用受控出口代理，或仅在受信环境显式设置 ZHUYE_FLOW_ALLOW_UNFILTERED_OS_NETWORK=true"
                    .to_string(),
            ));
        }
        let allow_network = !self.allowed_domains.is_empty() && allow_unfiltered;
        let os_sandbox = OsSandbox::resolve(
            Some(true),
            vec![workspace_dir.to_path_buf(), scratch_dir.to_path_buf()],
            allow_network,
        );
        os_sandbox
            .enforce_or_fail()
            .map_err(|e| NodeError::Execution(format!("OS 沙箱初始化失败: {e}")))?;

        let mut seatbelt_profile_path = None;
        let mut cmd = match os_sandbox.status() {
            OsSandboxStatus::Seatbelt => {
                let (bin, args) = os_sandbox
                    .seatbelt_argv(workspace_dir, command)
                    .map_err(|e| NodeError::Execution(format!("生成 Seatbelt 策略失败: {e}")))?;
                if args.len() >= 2 && args[0] == "-f" {
                    seatbelt_profile_path = Some(PathBuf::from(&args[1]));
                }
                let mut c = Command::new(bin);
                c.args(args);
                c
            }
            #[cfg(target_os = "linux")]
            OsSandboxStatus::Landlock => {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                let hook = os_sandbox.landlock_pre_exec(workspace_dir.to_path_buf());
                unsafe {
                    c.pre_exec(hook);
                }
                c
            }
            _ => {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                c
            }
        };

        cmd.current_dir(workspace_dir)
            .env("ZHUYE_FLOW_ROUTE_FILE", route_file_env)
            .envs(extra_env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        Ok((cmd, seatbelt_profile_path))
    }

    /// 异步构建节点命令：当 OS 沙箱配置了 `allowed_domains` 且未开启放行开关时，
    /// 自动启动上游 `zhuye_sandbox::EgressProxyHandle` 并注入回环代理环境变量（启动失败 fail-closed）。
    pub async fn build_exec_command_with_egress(
        &self,
        command: &str,
        workspace_dir: &Path,
        scratch_dir: &Path,
        extra_env: &BTreeMap<String, String>,
        route_file_env: &str,
    ) -> Result<
        (
            Command,
            Option<PathBuf>,
            Option<zhuye_sandbox::EgressProxyHandle>,
        ),
        NodeError,
    > {
        let allow_unfiltered = matches!(
            std::env::var("ZHUYE_FLOW_ALLOW_UNFILTERED_OS_NETWORK").as_deref(),
            Ok("1") | Ok("true") | Ok("TRUE")
        );
        let needs_proxy = !self.uses_docker()
            && self.driver != SandboxDriver::Passthrough
            && !self.allowed_domains.is_empty()
            && !allow_unfiltered;
        if !needs_proxy {
            let (cmd, p) = self.build_exec_command(
                command,
                workspace_dir,
                scratch_dir,
                extra_env,
                route_file_env,
            )?;
            return Ok((cmd, p, None));
        }

        let proxy = zhuye_sandbox::EgressProxyHandle::start(zhuye_sandbox::EgressProxyConfig {
            policy: zhuye_sandbox::EgressPolicy::Allowlist {
                domains: self.allowed_domains.clone(),
            },
            credentials: Vec::new(),
            max_header_bytes: 64 * 1024,
        })
        .await
        .map_err(|e| NodeError::Execution(format!("启动 OS 沙箱出站白名单代理失败: {e}")))?;
        let proxy_url = proxy.proxy_url();

        let os_sandbox = OsSandbox::resolve(
            Some(true),
            vec![workspace_dir.to_path_buf(), scratch_dir.to_path_buf()],
            true,
        );
        os_sandbox
            .enforce_or_fail()
            .map_err(|e| NodeError::Execution(format!("OS 沙箱初始化失败: {e}")))?;

        let mut seatbelt_profile_path = None;
        let mut cmd = match os_sandbox.status() {
            OsSandboxStatus::Seatbelt => {
                let (bin, args) = os_sandbox
                    .seatbelt_argv(workspace_dir, command)
                    .map_err(|e| NodeError::Execution(format!("生成 Seatbelt 策略失败: {e}")))?;
                if args.len() >= 2 && args[0] == "-f" {
                    seatbelt_profile_path = Some(PathBuf::from(&args[1]));
                }
                let mut c = Command::new(bin);
                c.args(args);
                c
            }
            #[cfg(target_os = "linux")]
            OsSandboxStatus::Landlock => {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                let hook = os_sandbox.landlock_pre_exec(workspace_dir.to_path_buf());
                unsafe {
                    c.pre_exec(hook);
                }
                c
            }
            _ => {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                c
            }
        };

        cmd.current_dir(workspace_dir)
            .env("ZHUYE_FLOW_ROUTE_FILE", route_file_env)
            .envs(extra_env)
            .env("HTTP_PROXY", &proxy_url)
            .env("HTTPS_PROXY", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env("http_proxy", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("all_proxy", &proxy_url)
            .env("NO_PROXY", "")
            .env("no_proxy", "")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok((cmd, seatbelt_profile_path, Some(proxy)))
    }
}

/// 临时文件 RAII 清理守卫（Drop 时自动删除，防止超时/取消/异常路径泄漏密钥环境文件）。
pub struct TempFileGuard(pub PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// 同步原子写入权限为 `0600` 的 Docker `--env-file` 临时文件（防止密钥进入宿主机 argv 或短窗泄漏）。
pub fn write_sync_docker_env_file(
    scratch_dir: &Path,
    system_env: &[(&str, &str)],
    extra_env: &BTreeMap<String, String>,
) -> std::io::Result<PathBuf> {
    use std::io::Write;

    std::fs::create_dir_all(scratch_dir)?;
    let path = scratch_dir.join(format!(".cmd_env_{}", Uuid::new_v4().simple()));
    let mut content = String::new();
    for (k, v) in system_env {
        if !v.contains('\n') && !v.contains('\r') {
            content.push_str(&format!("{k}={v}\n"));
        }
    }
    for (k, v) in extra_env {
        if !v.contains('\n') && !v.contains('\r') {
            content.push_str(&format!("{k}={v}\n"));
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&path)?;
    file.write_all(content.as_bytes())?;
    Ok(path)
}

/// 构造 `docker exec` 命令并返回临时环境文件 RAII 守卫，确保命令结束/取消后立即删除临时密钥文件。
pub fn build_docker_exec_command(
    container_name: &str,
    extra_env: &BTreeMap<String, String>,
    system_env: &[(&str, &str)],
    prog: &str,
    args: &[&str],
) -> (Command, Option<TempFileGuard>) {
    let mut cmd = Command::new("docker");
    cmd.args(["exec", "-i", "-w", "/workspace"]);
    let guard = write_sync_docker_env_file(
        &std::env::temp_dir().join("zhuye-flow-env"),
        system_env,
        extra_env,
    )
    .ok()
    .map(|env_path| {
        cmd.arg("--env-file").arg(&env_path);
        TempFileGuard(env_path)
    });
    cmd.arg(container_name).arg(prog).args(args);
    (cmd, guard)
}
