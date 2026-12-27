#![deny(warnings)]
//! 子进程受控执行辅助：并发有界流式读写（防 pipe 死锁/OOM）、超时/取消强制回收与密钥值精确脱敏。

use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::NodeError;

/// 默认单流最大采集字节数（2 MiB，超出后安全丢弃剩余流以防死锁）。
pub const MAX_CMD_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// 执行命令并并发读取有界 stdout/stderr，返回 `(exit_code, redacted_stdout, redacted_stderr)`。
pub async fn run_command_capped(
    mut cmd: Command,
    timeout: Duration,
    cancel: &CancellationToken,
    secret_vals: &[&str],
) -> Result<(i32, String, String), NodeError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn()?;
    let out_task = child.stdout.take().map(|s| {
        tokio::spawn(flow_harness::host_exec::read_stream_capped(
            s,
            MAX_CMD_OUTPUT_BYTES,
        ))
    });
    let err_task = child.stderr.take().map(|s| {
        tokio::spawn(flow_harness::host_exec::read_stream_capped(
            s,
            MAX_CMD_OUTPUT_BYTES,
        ))
    });

    let wait_res = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return Err(NodeError::Cancelled);
        }
        res = tokio::time::timeout(timeout, child.wait()) => res,
    };

    let status = match wait_res {
        Ok(Ok(st)) => st,
        Ok(Err(e)) => return Err(NodeError::Io(e)),
        Err(_) => {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            return Err(NodeError::Timeout(timeout.as_secs()));
        }
    };
    let out_bytes = match out_task {
        Some(h) => h
            .await
            .ok()
            .and_then(Result::ok)
            .map(|(b, _)| b)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let err_bytes = match err_task {
        Some(h) => h
            .await
            .ok()
            .and_then(Result::ok)
            .map(|(b, _)| b)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    Ok((
        status.code().unwrap_or(-1),
        flow_domain::redact_with_values(&String::from_utf8_lossy(&out_bytes), secret_vals),
        flow_domain::redact_with_values(&String::from_utf8_lossy(&err_bytes), secret_vals),
    ))
}
