//! Agent 角色生命周期钩子（`role.hooks`）统一执行器。
//!
//! 同时服务于 `ZhuYeNativeHarness` 与全部外部 CLI Harness，在 `session_start` 与 `stop`
//! 阶段安全执行角色绑定的 `shell` / `python` 钩子脚本，支持 Docker 沙箱容器内运行、
//! 宿主机最小清洗环境、超时取消以及标准化 `FlowEvent` 审计留痕。

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

use flow_protocol::{AgentHookSpec, FlowEvent, FlowEventCategory};
use tokio::process::Command;
use zhuye_sanitize::redact_string;

use crate::external::sandbox::TempFileGuard;
use crate::{HarnessError, HarnessInvocation};

const SAFE_HOOK_ENV_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TZ",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// 按事件名执行当前角色绑定的全部生命周期钩子（当前支持 `session_start` / `stop`）。
///
/// - `session_start` 钩子非零退出或超时将阻断节点执行（返回 `Err`）；
/// - `stop` 钩子失败仅记录告警事件而不覆盖节点自身产物。
pub(crate) async fn run_role_hooks(
    inv: &HarnessInvocation,
    event_name: &str,
    extra_vars: &[(&str, &str)],
) -> Result<(), HarnessError> {
    let Some(role) = inv.role.as_ref() else {
        return Ok(());
    };
    let matched: Vec<&AgentHookSpec> = role
        .hooks
        .iter()
        .filter(|h| h.event.eq_ignore_ascii_case(event_name) && !h.script.trim().is_empty())
        .collect();
    if matched.is_empty() {
        return Ok(());
    }

    let fail_fast = event_name.eq_ignore_ascii_case("session_start");
    for hook in matched {
        if inv.cancel.is_cancelled() {
            return Err(HarnessError::Cancelled);
        }
        emit_hook_event(
            inv,
            "hook.started",
            serde_json::json!({
                "hook_id": hook.id,
                "hook_name": hook.name,
                "event": event_name,
                "language": hook.language,
            }),
        )
        .await;

        let res = execute_single_hook(inv, hook, event_name, extra_vars).await;
        match res {
            Ok((code, stdout, stderr)) => {
                let ok = code == 0;
                emit_hook_event(
                    inv,
                    "hook.finished",
                    serde_json::json!({
                        "hook_id": hook.id,
                        "hook_name": hook.name,
                        "event": event_name,
                        "exit_code": code,
                        "ok": ok,
                        "stdout": redact_string(&stdout),
                        "stderr": redact_string(&stderr),
                    }),
                )
                .await;
                if !ok && fail_fast {
                    return Err(HarnessError::Execution(format!(
                        "角色钩子 `{}` ({event_name}) 非零退出 code={code}: {}",
                        hook.name,
                        redact_string(stderr.trim())
                    )));
                }
            }
            Err(HarnessError::Cancelled) => return Err(HarnessError::Cancelled),
            Err(err) => {
                emit_hook_event(
                    inv,
                    "hook.finished",
                    serde_json::json!({
                        "hook_id": hook.id,
                        "hook_name": hook.name,
                        "event": event_name,
                        "ok": false,
                        "error": redact_string(&err.to_string()),
                    }),
                )
                .await;
                if fail_fast {
                    return Err(err);
                }
                tracing::warn!(
                    hook = %hook.name,
                    event = %event_name,
                    error = %err,
                    "角色收尾钩子执行失败，已忽略"
                );
            }
        }
    }
    Ok(())
}

async fn emit_hook_event(inv: &HarnessInvocation, event_type: &str, payload: serde_json::Value) {
    let mut ev = FlowEvent::new(
        inv.run_id,
        Some(inv.node_id.clone()),
        FlowEventCategory::Control,
        event_type,
        payload,
    );
    ev.stream = Some("system".to_string());
    let _ = inv.event_tx.send(ev).await;
}

async fn execute_single_hook(
    inv: &HarnessInvocation,
    hook: &AgentHookSpec,
    event_name: &str,
    extra_vars: &[(&str, &str)],
) -> Result<(i32, String, String), HarnessError> {
    let (interp, flag) = match hook.language.trim().to_ascii_lowercase().as_str() {
        "python" | "python3" => ("python3", "-c"),
        _ => ("sh", "-c"),
    };

    // 最小权限原则：钩子仅接收运行上下文元数据，不再无差别泄露 Run 全量密钥环境变量。
    let mut hook_env: BTreeMap<String, String> = BTreeMap::new();
    hook_env.insert("ZHUYE_FLOW_HOOK_EVENT".to_string(), event_name.to_string());
    hook_env.insert("ZHUYE_FLOW_HOOK_ID".to_string(), hook.id.clone());
    hook_env.insert("ZHUYE_FLOW_NODE_ID".to_string(), inv.node_id.clone());
    hook_env.insert("ZHUYE_FLOW_RUN_ID".to_string(), inv.run_id.to_string());
    for (k, v) in extra_vars {
        hook_env.insert((*k).to_string(), (*v).to_string());
    }

    let timeout = Duration::from_secs(hook.timeout_secs.clamp(1, 300));
    let mut _env_guard: Option<TempFileGuard> = None;
    let mut cmd = if let Some(cname) = inv
        .docker_container
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let env_path =
            crate::sandbox_agent_exec::write_docker_env_file(&inv.scratch_dir, &[], &hook_env)
                .await?;
        let mut c = Command::new("docker");
        c.args(["exec", "-i", "-w", "/workspace", "--env-file"])
            .arg(&env_path)
            .arg(cname)
            .arg("timeout")
            .arg(timeout.as_secs().to_string())
            .arg(interp)
            .arg(flag)
            .arg(&hook.script);
        _env_guard = Some(TempFileGuard::new(env_path));
        c
    } else {
        crate::host_exec::ensure_host_exec_allowed(&format!("角色钩子 `{}`", hook.name))
            .map_err(HarnessError::Execution)?;
        let mut c = Command::new(interp);
        c.arg(flag)
            .arg(&hook.script)
            .current_dir(&inv.workspace_dir)
            .env_clear();
        for key in SAFE_HOOK_ENV_KEYS {
            if let Ok(val) = std::env::var(key)
                && !val.is_empty()
            {
                c.env(key, val);
            }
        }
        c.envs(&hook_env);
        c
    };
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| HarnessError::Execution(format!("启动角色钩子 `{}` 失败: {e}", hook.name)))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let run_fut = async move {
        let out_fut = async move {
            match stdout_pipe {
                Some(r) => crate::host_exec::read_stream_capped(r, 128 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let err_fut = async move {
            match stderr_pipe {
                Some(r) => crate::host_exec::read_stream_capped(r, 64 * 1024).await,
                None => Ok((Vec::new(), false)),
            }
        };
        let (status, out_res, err_res) = tokio::join!(child.wait(), out_fut, err_fut);
        Ok::<_, std::io::Error>((status?, out_res?.0, err_res?.0))
    };
    let (status, out_bytes, err_bytes) = tokio::select! {
        _ = inv.cancel.cancelled() => return Err(HarnessError::Cancelled),
        res = tokio::time::timeout(timeout, run_fut) => match res {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return Err(HarnessError::Execution(format!("角色钩子 `{}` 执行异常: {e}", hook.name))),
            Err(_) => return Err(HarnessError::Execution(format!("角色钩子 `{}` 超时（{}s）", hook.name, timeout.as_secs()))),
        }
    };
    let code = status.code().unwrap_or(-1);
    let secret_vals: Vec<&str> = inv.env.values().map(String::as_str).collect();
    let stdout =
        flow_domain::redact_with_values(&String::from_utf8_lossy(&out_bytes), &secret_vals);
    let stderr =
        flow_domain::redact_with_values(&String::from_utf8_lossy(&err_bytes), &secret_vals);
    Ok((code, stdout, stderr))
}
