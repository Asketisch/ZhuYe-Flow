#![deny(warnings)]
//! 远程执行机（Runner）客户端守护进程：绑定码注册、本地运行时探针上报、心跳保活与任务认领。

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use uuid::Uuid;

/// 探测本机可用 CLI 与容器运行时清单。
pub fn probe_local_runtimes() -> Vec<Value> {
    let candidates = [
        ("zhuye", "true"),
        ("git", "git"),
        ("docker", "docker"),
        ("claude-code", "claude"),
        ("codex", "codex"),
        ("cursor", "cursor-agent"),
        ("opencode", "opencode"),
        ("codebuddy", "codebuddy"),
        ("kimi-code", "kimi"),
        ("deepseek", "deepseek"),
        ("pi", "pi"),
        ("antigravity", "agy"),
        ("zcode", "zcode"),
    ];
    let mut out = Vec::new();
    for (id, bin) in candidates {
        let avail = if id == "zhuye" {
            true
        } else {
            std::process::Command::new("which")
                .arg(bin)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        };
        out.push(json!({
            "executor_id": id,
            "available": avail,
            "binary": bin,
        }));
    }
    out
}

/// 启动远程 Runner 注册或心跳轮询守护循环（支持 `--once` 单次健康闭环）。
pub async fn run_runner_daemon(
    url: String,
    bind_code: Option<String>,
    token: Option<String>,
    name: String,
    once: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let base = url.trim_end_matches('/').to_string();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?;

    let runtimes = json!(probe_local_runtimes());
    let hostname = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("HOST"))
        .unwrap_or_else(|_| "local-runner".to_string());
    let os_arch = format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH);

    let runner_token = if let Some(tok) = token.filter(|s| !s.trim().is_empty()) {
        tok
    } else if let Some(code) = bind_code.filter(|s| !s.trim().is_empty()) {
        let resp = http
            .post(format!("{base}/api/v1/runners/register"))
            .json(&json!({
                "bind_code": code,
                "name": name,
                "hostname": hostname,
                "os_arch": os_arch,
                "runtimes": runtimes,
                "capabilities": { "probe": true, "os": std::env::consts::OS }
            }))
            .send()
            .await?;
        if !resp.status().is_success() {
            let txt = resp.text().await.unwrap_or_default();
            return Err(format!("Runner 注册失败: {txt}").into());
        }
        let body: Value = resp.json().await?;
        let tok = body
            .get("runner_token")
            .and_then(|v| v.as_str())
            .ok_or("注册响应缺少 runner_token")?
            .to_string();
        println!("Runner 注册成功：id={}", body["runner"]["id"]);
        tok
    } else {
        return Err("必须提供 --bind-code 或 --token".into());
    };

    loop {
        let rt_list = tokio::task::spawn_blocking(probe_local_runtimes)
            .await
            .unwrap_or_default();
        let _ = http
            .post(format!("{base}/api/v1/runners/heartbeat"))
            .header("X-Runner-Token", &runner_token)
            .json(&json!({ "active_runs": 0, "runtimes": rt_list }))
            .send()
            .await;

        if let Ok(poll_resp) = http
            .post(format!("{base}/api/v1/runners/tasks/poll"))
            .header("X-Runner-Token", &runner_token)
            .send()
            .await
            && let Ok(body) = poll_resp.json::<Value>().await
            && let Some(task) = body.get("task").filter(|v| v.is_object())
            && let Some(tid) = task
                .get("id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok())
        {
            let action = task.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let (succeeded, result) = match action {
                "probe_runtimes" => {
                    let list = tokio::task::spawn_blocking(probe_local_runtimes)
                        .await
                        .unwrap_or_default();
                    (true, json!({ "runtimes": list }))
                }
                other => (
                    false,
                    json!({
                        "ok": false,
                        "error": format!("当前 Runner 守护进程尚未实现动作 `{other}`，拒绝假报成功"),
                    }),
                ),
            };
            let _ = http
                .post(format!("{base}/api/v1/runners/tasks/{tid}/complete"))
                .header("X-Runner-Token", &runner_token)
                .json(&json!({ "succeeded": succeeded, "result": result }))
                .send()
                .await;
        }

        if once {
            break;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }

    Ok(())
}
