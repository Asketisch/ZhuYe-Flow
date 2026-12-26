#![deny(warnings)]
//! ToolHub `script` 运行时：受控沙箱执行 Python / Shell / Node 脚本（JSON stdin → stdout）。

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};

use flow_protocol::ScriptLanguage;
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use zhuye_sanitize::redact_string;

use super::{ToolHubExecContext, ToolHubExecResult};

/// 允许脚本子进程继承的最小基础环境变量，严禁泄露主密钥或数据库连接串。
const SAFE_SCRIPT_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TZ",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
];

fn sanitize_key(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// 在宿主机或 Docker 沙箱容器内执行受控脚本工具。
#[allow(clippy::too_many_arguments)]
pub async fn execute_script(
    tool_key: &str,
    language: ScriptLanguage,
    entrypoint_code: &str,
    files: &BTreeMap<String, String>,
    required_secrets: &[String],
    timeout: Duration,
    input: &Value,
    ctx: &ToolHubExecContext,
) -> ToolHubExecResult {
    let started = Instant::now();
    let run_dir = ctx.scratch_dir.join("toolhub").join(format!(
        "{}_{}",
        sanitize_key(tool_key),
        uuid::Uuid::new_v4().simple()
    ));
    if let Err(e) = tokio::fs::create_dir_all(&run_dir).await {
        return ToolHubExecResult::err(format!("创建脚本隔离目录失败: {e}"), 0);
    }

    let (entry_name, interpreter) = match language {
        ScriptLanguage::Python => ("main.py", "python3"),
        ScriptLanguage::Shell => ("main.sh", "bash"),
        ScriptLanguage::Node => ("main.mjs", "node"),
    };
    let entry_path = run_dir.join(entry_name);
    if let Err(e) = tokio::fs::write(&entry_path, entrypoint_code.as_bytes()).await {
        return ToolHubExecResult::err(format!("写入工具入口脚本失败: {e}"), 0);
    }
    for (rel, body) in files {
        let Ok(clean) = flow_domain::validate_workspace_rel_path(rel, false) else {
            return ToolHubExecResult::err(format!("脚本附带文件路径非法: {rel}"), 0);
        };
        let target = run_dir.join(clean);
        if let Some(parent) = target.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            return ToolHubExecResult::err(format!("创建附带文件目录失败: {e}"), 0);
        }
        if let Err(e) = tokio::fs::write(&target, body.as_bytes()).await {
            return ToolHubExecResult::err(format!("写入附带文件 `{rel}` 失败: {e}"), 0);
        }
    }

    // 仅注入工具显式声明的 required_secrets，绝不向脚本泄露无关凭据。
    let mut scoped_env = BTreeMap::new();
    for key in SAFE_SCRIPT_ENV {
        if let Ok(val) = std::env::var(key) {
            scoped_env.insert((*key).to_string(), val);
        }
    }
    for sec in required_secrets {
        if let Some(val) = ctx.env.get(sec) {
            scoped_env.insert(sec.clone(), val.clone());
        }
    }

    let mut cmd = if let Some(cname) = ctx
        .docker_container
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let container_entry =
            crate::sandbox_agent_exec::map_host_to_container_path(&entry_path, &ctx.workspace_dir);
        let mut c = Command::new("docker");
        c.args(["exec", "-i", "-w", "/workspace"]);
        if !required_secrets.is_empty() {
            let env_file = run_dir.join(".tool.env");
            let mut env_body = String::new();
            for sec in required_secrets {
                if let Some(val) = ctx.env.get(sec) {
                    env_body.push_str(&format!("{sec}={}\n", val.replace('\n', "")));
                }
            }
            if let Err(e) = tokio::fs::write(&env_file, env_body.as_bytes()).await {
                return ToolHubExecResult::err(format!("写入容器 env-file 失败: {e}"), 0);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&env_file, std::fs::Permissions::from_mode(0o600));
            }
            c.arg("--env-file").arg(&env_file);
        }
        c.args([cname, interpreter, &container_entry]);
        c
    } else {
        let mut c = Command::new(interpreter);
        c.arg(&entry_path)
            .current_dir(&ctx.workspace_dir)
            .env_clear()
            .envs(&scoped_env);
        c
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ToolHubExecResult::err(
                format!("启动解释器 `{interpreter}` 失败: {e}"),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let payload = serde_json::to_vec(input).unwrap_or_else(|_| b"{}".to_vec());
        let _ = stdin.write_all(&payload).await;
        let _ = stdin.shutdown().await;
    }

    let wait_fut = child.wait_with_output();
    let output = tokio::select! {
        _ = ctx.cancel.cancelled() => {
            return ToolHubExecResult::err("脚本工具执行被取消", started.elapsed().as_millis() as u64);
        }
        res = tokio::time::timeout(timeout, wait_fut) => match res {
            Ok(Ok(out)) => out,
            Ok(Err(e)) => {
                return ToolHubExecResult::err(
                    format!("等待脚本输出失败: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
            Err(_) => {
                return ToolHubExecResult::err(
                    format!("脚本工具执行超时（>{}s）", timeout.as_secs()),
                    started.elapsed().as_millis() as u64,
                );
            }
        }
    };

    let elapsed = started.elapsed().as_millis() as u64;
    let raw_out = redact_string(&String::from_utf8_lossy(&output.stdout));
    let raw_err = redact_string(&String::from_utf8_lossy(&output.stderr));
    let (out_preview, _) = flow_domain::truncate_preview_utf8(&raw_out, 64 * 1024);
    let stderr_opt = if raw_err.trim().is_empty() {
        None
    } else {
        Some(flow_domain::truncate_preview_utf8(&raw_err, 8 * 1024).0)
    };

    if !output.status.success() {
        let code = output.status.code().unwrap_or(-1);
        return ToolHubExecResult {
            ok: false,
            output_text: out_preview,
            output_json: None,
            stderr: stderr_opt.clone(),
            duration_ms: elapsed,
            error: Some(format!(
                "脚本退出码非零（exit={code}）: {}",
                stderr_opt.unwrap_or_default()
            )),
        };
    }

    let parsed_json = serde_json::from_str::<Value>(out_preview.trim()).ok();
    ToolHubExecResult {
        ok: true,
        output_text: out_preview,
        output_json: parsed_json,
        stderr: stderr_opt,
        duration_ms: elapsed,
        error: None,
    }
}
