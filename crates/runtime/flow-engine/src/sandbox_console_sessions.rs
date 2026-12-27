//! Worker 侧沙箱控制台实时会话泵（交互式终端、日志 follow 与资源采样流）。

use std::process::Stdio;

use flow_domain::{compute_sandbox_spec_hash, redact_secrets};
use flow_protocol::SandboxSpec;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;

use crate::sandbox_console::{fetch_docker_inspect, sample_docker_stats};
use crate::{EngineError, WorkflowEngine};

/// 认领并驱动一条待处理的控制台会话（支持交互式 Shell、日志 follow 与资源采样流）。
pub async fn process_pending_console_sessions(engine: &WorkflowEngine) -> Result<(), EngineError> {
    let storage = engine.storage();
    let Some(session) = storage
        .sandbox_console()
        .claim_next_pending(&engine.config().worker_id)
        .await?
    else {
        return Ok(());
    };
    let Some(sbx) = storage.sandboxes().get_by_id(session.sandbox_id).await? else {
        let _ = storage
            .sandbox_console()
            .close_session(session.id, "error", Some("沙箱不存在"))
            .await;
        return Ok(());
    };
    let Some(cname) = sbx.container_name.clone().filter(|s| !s.trim().is_empty()) else {
        let _ = storage
            .sandbox_console()
            .close_session(
                session.id,
                "error",
                Some("当前沙箱未绑定运行中的 Docker 容器"),
            )
            .await;
        return Ok(());
    };
    let st = storage.clone();
    let sid = session.id;
    let kind = session.kind.clone();
    let shell = session.shell.clone();
    let spec: SandboxSpec = serde_json::from_value(sbx.spec_json).unwrap_or_default();
    let expected_hash = compute_sandbox_spec_hash(&spec);

    tokio::spawn(async move {
        let res = match kind.as_str() {
            "logs" => pump_container_logs(&st, sid, &cname).await,
            "stats" => pump_container_stats(&st, sid, &cname, &expected_hash).await,
            "terminal" => pump_container_terminal(&st, sid, &cname, &shell).await,
            other => Err(format!("不支持的控制台会话类型: {other}")),
        };
        match res {
            Ok(()) => {
                let _ = st
                    .sandbox_console()
                    .close_session(sid, "closed", None)
                    .await;
            }
            Err(e) => {
                let _ = st
                    .sandbox_console()
                    .close_session(sid, "error", Some(&e))
                    .await;
            }
        }
        let _ = st.event_bus().notify_console_io(sid).await;
    });
    Ok(())
}

async fn pump_container_logs(
    storage: &flow_storage::PgStorage,
    session_id: Uuid,
    container_name: &str,
) -> Result<(), String> {
    let mut child = Command::new("docker")
        .args(["logs", "-f", "--tail", "200", "-t", container_name])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("启动 docker logs -f 失败: {e}"))?;
    let mut out_reader = BufReader::new(child.stdout.take().ok_or("stdout missing")?).lines();
    let mut err_reader = BufReader::new(child.stderr.take().ok_or("stderr missing")?).lines();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(600);
    let mut last_status_check = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => break,
            line = out_reader.next_line() => match line {
                Ok(Some(l)) => {
                    let _ = storage.sandbox_console().push_frame(session_id, "stdout", &redact_secrets(&l)).await;
                    let _ = storage.event_bus().notify_console_io(session_id).await;
                }
                _ => break,
            },
            line = err_reader.next_line() => if let Ok(Some(l)) = line {
                let _ = storage.sandbox_console().push_frame(session_id, "stderr", &redact_secrets(&l)).await;
                let _ = storage.event_bus().notify_console_io(session_id).await;
            },
        }
        if last_status_check.elapsed() >= std::time::Duration::from_secs(1) {
            last_status_check = tokio::time::Instant::now();
            if storage
                .sandbox_console()
                .get_session(session_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|s| s.status != "active")
            {
                break;
            }
        }
    }
    let _ = child.kill().await;
    Ok(())
}

async fn pump_container_stats(
    storage: &flow_storage::PgStorage,
    session_id: Uuid,
    container_name: &str,
    expected_hash: &str,
) -> Result<(), String> {
    if let Ok(snap) = fetch_docker_inspect(container_name, Some(expected_hash)).await
        && let Ok(Some(sess)) = storage.sandbox_console().get_session(session_id).await
    {
        let _ = storage
            .sandboxes()
            .update_runtime_snapshot(sess.sandbox_id, &snap, Some(expected_hash))
            .await;
    }
    for _ in 0..120 {
        if let Some(sess) = storage
            .sandbox_console()
            .get_session(session_id)
            .await
            .map_err(|e| e.to_string())?
        {
            if sess.status != "active" {
                break;
            }
            if let Ok(sample) = sample_docker_stats(container_name).await {
                let _ = storage
                    .sandboxes()
                    .update_stats(sess.sandbox_id, &sample)
                    .await;
                let json = serde_json::to_string(&sample).unwrap_or_default();
                let _ = storage
                    .sandbox_console()
                    .push_frame(session_id, "stdout", &json)
                    .await;
                let _ = storage.event_bus().notify_console_io(session_id).await;
            }
        } else {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    Ok(())
}

async fn pump_container_terminal(
    storage: &flow_storage::PgStorage,
    session_id: Uuid,
    container_name: &str,
    shell: &str,
) -> Result<(), String> {
    let safe_shell = if matches!(shell, "/bin/bash" | "/bin/sh" | "sh" | "bash") {
        shell
    } else {
        "/bin/sh"
    };
    let mut child = Command::new("docker")
        .args([
            "exec",
            "-i",
            "-w",
            "/workspace",
            container_name,
            safe_shell,
            "-i",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("启动交互式终端失败: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("stdin missing")?;
    let st_out = storage.clone();
    let stdout = child.stdout.take().ok_or("stdout missing")?;
    let out_task = tokio::spawn(async move {
        let mut r = BufReader::new(stdout).lines();
        while let Ok(Some(l)) = r.next_line().await {
            let _ = st_out
                .sandbox_console()
                .push_frame(session_id, "stdout", &redact_secrets(&l))
                .await;
            let _ = st_out.event_bus().notify_console_io(session_id).await;
        }
    });
    let st_err = storage.clone();
    let stderr = child.stderr.take().ok_or("stderr missing")?;
    let err_task = tokio::spawn(async move {
        let mut r = BufReader::new(stderr).lines();
        while let Ok(Some(l)) = r.next_line().await {
            let _ = st_err
                .sandbox_console()
                .push_frame(session_id, "stderr", &redact_secrets(&l))
                .await;
            let _ = st_err.event_bus().notify_console_io(session_id).await;
        }
    });

    let mut cursor = 0i64;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(1800);
    loop {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        if let Ok(frames) = storage
            .sandbox_console()
            .list_frames_after(session_id, cursor, &["stdin", "signal", "control"], 64)
            .await
        {
            for f in frames {
                cursor = f.seq;
                match f.direction.as_str() {
                    "stdin" => {
                        let _ = stdin.write_all(f.data.as_bytes()).await;
                        let _ = stdin.flush().await;
                    }
                    "control" if f.data == "close" => {
                        let _ = child.kill().await;
                        let _ = out_task.await;
                        let _ = err_task.await;
                        return Ok(());
                    }
                    _ => {}
                }
            }
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    }
    let _ = child.kill().await;
    let _ = out_task.await;
    let _ = err_task.await;
    Ok(())
}
