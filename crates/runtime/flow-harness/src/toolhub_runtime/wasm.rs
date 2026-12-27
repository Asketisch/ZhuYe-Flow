#![deny(warnings)]
//! ToolHub `wasm` 运行时：只读消费上游 `zhuye_wasm::WasmTool`，零子进程沙箱执行 `.wasm` 组件。

use std::time::{Duration, Instant};

use serde_json::Value;
use zhuye_tools::{Tool, ToolContext};
use zhuye_wasm::{HostHttpConfig, PluginKvStore, WasmTool, WasmTrustPolicy, sha256_hex};

use super::{ToolHubExecContext, ToolHubExecResult, resolve_artifact_path};

/// 校验 `.wasm` 产物 SHA-256 并经上游 `zhuye_wasm::WasmTool` 进程内执行。
#[allow(clippy::too_many_arguments)]
pub async fn execute_wasm(
    tool_key: &str,
    artifact_uri: &str,
    expected_sha256: &str,
    _signature_hex: Option<&str>,
    config_json: Option<&str>,
    allowed_domains: &[String],
    timeout: Duration,
    input: Value,
    ctx: &ToolHubExecContext,
) -> ToolHubExecResult {
    let started = Instant::now();
    let wasm_path = match resolve_artifact_path(
        artifact_uri,
        &ctx.workspace_dir,
        ctx.artifact_root_dir.as_deref(),
    ) {
        Ok(p) => p,
        Err(e) => return ToolHubExecResult::err(e, 0),
    };

    const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
    match tokio::fs::metadata(&wasm_path).await {
        Ok(meta) if meta.len() > MAX_WASM_BYTES => {
            return ToolHubExecResult::err(
                format!(
                    "WASM 工具 `{tool_key}` 产物过大（{} 字节 > {} 字节上限）",
                    meta.len(),
                    MAX_WASM_BYTES
                ),
                started.elapsed().as_millis() as u64,
            );
        }
        Ok(_) => {}
        Err(e) => {
            return ToolHubExecResult::err(
                format!(
                    "读取 WASM 工具 `{tool_key}` 元信息失败（{}）: {e}",
                    wasm_path.display()
                ),
                started.elapsed().as_millis() as u64,
            );
        }
    }

    let bytes = match tokio::fs::read(&wasm_path).await {
        Ok(b) => b,
        Err(e) => {
            return ToolHubExecResult::err(
                format!(
                    "读取 WASM 工具 `{tool_key}` 产物失败（{}）: {e}",
                    wasm_path.display()
                ),
                started.elapsed().as_millis() as u64,
            );
        }
    };

    // 强制完整性校验，防止产物被篡改或指向错误版本。
    let actual_sha256 = sha256_hex(&bytes);
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256.trim()) {
        return ToolHubExecResult::err(
            format!(
                "WASM 工具 `{tool_key}` SHA-256 校验失败（expected={}, actual={}）",
                expected_sha256.trim(),
                actual_sha256
            ),
            started.elapsed().as_millis() as u64,
        );
    }

    let http_cfg = HostHttpConfig::allowlist(allowed_domains.to_vec());

    let tool = tokio::select! {
        _ = ctx.cancel.cancelled() => {
            return ToolHubExecResult::err("WASM 工具装载被取消", started.elapsed().as_millis() as u64);
        }
        r = tokio::time::timeout(
            timeout,
            WasmTool::from_file_with_options(
                &wasm_path,
                config_json.unwrap_or("{}"),
                PluginKvStore::new(),
                http_cfg,
                WasmTrustPolicy::Off,
            ),
        ) => match r {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                return ToolHubExecResult::err(
                    format!("装载 WASM 工具 `{tool_key}` 组件失败: {e}"),
                    started.elapsed().as_millis() as u64,
                );
            }
            Err(_) => {
                return ToolHubExecResult::err(
                    format!("WASM 工具 `{tool_key}` 编译装载超时（>{}s）", timeout.as_secs()),
                    started.elapsed().as_millis() as u64,
                );
            }
        }
    };

    let mut tctx = ToolContext::for_workspace(&ctx.workspace_dir);
    tctx.cancel = ctx.cancel.clone();

    let exec_res = tokio::select! {
        _ = ctx.cancel.cancelled() => {
            return ToolHubExecResult::err("WASM 工具执行被取消", started.elapsed().as_millis() as u64);
        }
        r = tokio::time::timeout(timeout, tool.execute(tctx, input)) => match r {
            Ok(inner) => inner,
            Err(_) => {
                return ToolHubExecResult::err(
                    format!("WASM 工具 `{tool_key}` 执行超时（>{}s）", timeout.as_secs()),
                    started.elapsed().as_millis() as u64,
                );
            }
        }
    };

    let elapsed = started.elapsed().as_millis() as u64;
    match exec_res {
        Ok(out) => {
            let text = out
                .content
                .into_iter()
                .filter_map(|b| match b {
                    zhuye_protocol::ContentBlock::Text { text } => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            let parsed_json = serde_json::from_str::<Value>(text.trim()).ok();
            ToolHubExecResult {
                ok: !out.is_error,
                output_text: text.clone(),
                output_json: parsed_json,
                stderr: None,
                duration_ms: elapsed,
                error: if out.is_error { Some(text) } else { None },
            }
        }
        Err(err) => {
            ToolHubExecResult::err(format!("WASM 工具 `{tool_key}` 执行报错: {err}"), elapsed)
        }
    }
}
