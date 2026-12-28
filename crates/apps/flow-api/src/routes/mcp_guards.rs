#![deny(warnings)]
//! MCP 网关安全守卫：写操作 `request_id` 幂等回执、参数指纹核对、PAT 作用域裁剪、每小时写限流与最近 200 条审计事件。

use std::fmt::Write as _;
use std::future::Future;

use axum::Json;
use axum::extract::{Query, State};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use flow_storage::McpClaimResult;

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiError;

/// 默认滚动一小时内单认证主体允许的最大 MCP 写操作次数。
pub const DEFAULT_MAX_WRITES_PER_HOUR: i64 = 60;

/// 判断给定 MCP 工具名是否属于会修改状态或触发执行的写操作。
pub fn is_write_tool(name: &str) -> bool {
    matches!(
        name,
        "trigger_run"
            | "approve_run"
            | "reject_run"
            | "pass_node"
            | "retry_node"
            | "cancel_run"
            | "create_issue"
            | "release_evolution_proposal"
            | "create_runner_bind_code"
            | "test_notification_bot"
            | "pause_run"
            | "resume_run"
            | "set_run_breakpoints"
            | "submit_node_input"
            | "jump_to_node"
    )
}

/// 根据认证主体构造稳定隔离键（避免不同 PAT 授权互相读取幂等回执）。
pub fn actor_scope_key(auth: &AuthUser) -> String {
    let proj = auth
        .token_project_id
        .map_or_else(|| "all".to_string(), |id| id.to_string());
    let scopes = match &auth.token_scopes {
        None => "session".to_string(),
        Some(list) => {
            let mut sorted = list.clone();
            sorted.sort();
            sorted.dedup();
            sha256_hex(sorted.join(",").as_bytes())[..16].to_string()
        }
    };
    format!("{}:{proj}:{scopes}", auth.user_id)
}

/// 判断 PAT 作用域是否允许执行 MCP 写工具（交互式会话默认允许，最终仍由路由内 RBAC 兜底）。
pub fn token_allows_writes(auth: &AuthUser) -> bool {
    let Some(scopes) = &auth.token_scopes else {
        return true;
    };
    if scopes.is_empty() {
        return false;
    }
    scopes.iter().any(|s| {
        let lower = s.trim().to_ascii_lowercase();
        lower == "*"
            || lower == "admin"
            || lower == "write"
            || lower.ends_with(":write")
            || lower.contains("trigger")
            || lower.contains("operate")
    })
}

/// 计算归一化请求指纹（剔除 `request_id` 本身，按键排序序列化后做 SHA-256）。
pub fn compute_request_fingerprint(tool_name: &str, args: &Value) -> String {
    let canonical = canonicalize_without_request_id(args);
    let payload = json!({ "tool": tool_name, "args": canonical });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    sha256_hex(&bytes)
}

fn canonicalize_without_request_id(val: &Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut sorted = serde_json::Map::new();
            let mut keys: Vec<&String> =
                map.keys().filter(|k| k.as_str() != "request_id").collect();
            keys.sort();
            for k in keys {
                sorted.insert(k.clone(), canonicalize_without_request_id(&map[k]));
            }
            Value::Object(sorted)
        }
        Value::Array(arr) => {
            Value::Array(arr.iter().map(canonicalize_without_request_id).collect())
        }
        other => other.clone(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn max_writes_per_hour() -> i64 {
    std::env::var("ZHUYE_FLOW_MCP_MAX_WRITES_PER_HOUR")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map_or(DEFAULT_MAX_WRITES_PER_HOUR, |n| n.clamp(1, 10_000))
}

fn extract_request_id(args: &Value) -> Result<Option<String>, String> {
    let Some(raw) = args.get("request_id") else {
        return Ok(None);
    };
    if raw.is_null() {
        return Ok(None);
    }
    let Some(s) = raw.as_str() else {
        return Err("request_id 必须为字符串".to_string());
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.len() > 128
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(
            "request_id 仅允许 1..=128 位 ASCII 字母/数字/连字符/下划线/点/冒号".to_string(),
        );
    }
    Ok(Some(trimmed.to_string()))
}

/// 按认证主体权限裁剪 `tools/list`，并给写工具追加可选 `request_id` 幂等键说明。
pub fn prepare_tool_list(auth: &AuthUser, tools: &mut Vec<Value>) {
    let allow_write = token_allows_writes(auth);
    if !allow_write {
        tools.retain(|t| {
            t.get("name")
                .and_then(Value::as_str)
                .is_none_or(|n| !is_write_tool(n))
        });
    }
    for tool in tools.iter_mut() {
        let is_write = tool
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(is_write_tool);
        if is_write
            && let Some(props) = tool
                .get_mut("inputSchema")
                .and_then(|s| s.get_mut("properties"))
                .and_then(Value::as_object_mut)
        {
            props.entry("request_id".to_string()).or_insert_with(|| {
                json!({
                    "type": "string",
                    "description": "可选幂等请求 ID（重试须保持参数一致，避免重复触发副作用）"
                })
            });
        }
    }
}

/// 执行带作用域检查、滑动窗口限流、幂等回执与审计记录的 MCP 工具调用。
pub async fn run_guarded_call<F, Fut>(
    state: AppState,
    auth: AuthUser,
    tool_name: &str,
    args: Value,
    exec: F,
) -> Result<Value, String>
where
    F: FnOnce(AppState, AuthUser, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let scope_key = actor_scope_key(&auth);
    let is_write = is_write_tool(tool_name);
    let req_id = extract_request_id(&args)?;

    if is_write && !token_allows_writes(&auth) {
        let _ = state
            .storage
            .mcp_receipts()
            .record_event(
                &scope_key,
                tool_name,
                true,
                "denied",
                req_id.as_deref(),
                "令牌为只读作用域",
            )
            .await;
        return Err(format!(
            "当前令牌为只读作用域，禁止调用写工具 `{tool_name}`"
        ));
    }

    if let Some(ref rid) = req_id {
        let fp = compute_request_fingerprint(tool_name, &args);
        match state
            .storage
            .mcp_receipts()
            .claim_or_fetch(&scope_key, rid, tool_name, &fp)
            .await
            .map_err(|e| e.to_string())?
        {
            McpClaimResult::Claimed => {}
            McpClaimResult::Existing(row) => {
                if row.tool_name != tool_name || row.request_fingerprint != fp {
                    let _ = state
                        .storage
                        .mcp_receipts()
                        .record_event(
                            &scope_key,
                            tool_name,
                            is_write,
                            "denied",
                            Some(rid),
                            "request_id 参数指纹冲突",
                        )
                        .await;
                    return Err(format!(
                        "request_id `{rid}` 已被不同工具或不同参数使用，拒绝重放"
                    ));
                }
                return match row.state.as_str() {
                    "completed" => {
                        let _ = state
                            .storage
                            .mcp_receipts()
                            .record_event(
                                &scope_key,
                                tool_name,
                                is_write,
                                "replayed",
                                Some(rid),
                                "幂等命中历史回执",
                            )
                            .await;
                        let mut val = row.response_json.unwrap_or_else(|| json!({}));
                        if let Some(obj) = val.as_object_mut() {
                            obj.insert("already_applied".to_string(), json!(true));
                        }
                        Ok(val)
                    }
                    "pending" | "outcome_unknown" => Err(format!(
                        "outcome_unknown: request_id `{rid}` 仍在处理中或结果未知，请先查询状态后再决定是否重发"
                    )),
                    _ => Err(row
                        .error_message
                        .unwrap_or_else(|| format!("request_id `{rid}` 上次执行已失败"))),
                };
            }
        }
    }

    if is_write {
        let recent = state
            .storage
            .mcp_receipts()
            .count_recent_writes(&scope_key, 60)
            .await
            .unwrap_or(0);
        let limit = max_writes_per_hour();
        if recent >= limit {
            let msg = format!("已达 MCP 每小时写操作上限（{limit} 次/小时）");
            if let Some(ref rid) = req_id {
                let _ = state
                    .storage
                    .mcp_receipts()
                    .fail_receipt(&scope_key, rid, &msg)
                    .await;
            }
            let _ = state
                .storage
                .mcp_receipts()
                .record_event(
                    &scope_key,
                    tool_name,
                    true,
                    "rate_limited",
                    req_id.as_deref(),
                    &msg,
                )
                .await;
            return Err(msg);
        }
    }

    let result = exec(state.clone(), auth, args).await;
    match &result {
        Ok(data) => {
            if let Some(ref rid) = req_id {
                let _ = state
                    .storage
                    .mcp_receipts()
                    .complete_receipt(&scope_key, rid, data)
                    .await;
            }
            let _ = state
                .storage
                .mcp_receipts()
                .record_event(&scope_key, tool_name, is_write, "ok", req_id.as_deref(), "")
                .await;
        }
        Err(msg) => {
            if let Some(ref rid) = req_id {
                let _ = state
                    .storage
                    .mcp_receipts()
                    .fail_receipt(&scope_key, rid, msg)
                    .await;
            }
            let _ = state
                .storage
                .mcp_receipts()
                .record_event(
                    &scope_key,
                    tool_name,
                    is_write,
                    "error",
                    req_id.as_deref(),
                    msg,
                )
                .await;
        }
    }
    result
}

#[derive(Debug, Deserialize)]
pub struct ListMcpEventsQuery {
    pub limit: Option<i64>,
}

/// 查询最近 200 条 MCP 网关调用审计事件（管理员看全局，普通用户仅看自身作用域）。
pub async fn list_mcp_events(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListMcpEventsQuery>,
) -> Result<Json<Value>, ApiError> {
    let scope = if auth.platform_role == flow_domain::PlatformRole::PlatformAdmin
        && auth.token_project_id.is_none()
        && auth.token_scopes.is_none()
    {
        None
    } else {
        Some(actor_scope_key(&auth))
    };
    let items = state
        .storage
        .mcp_receipts()
        .list_recent_events(scope.as_deref(), q.limit.unwrap_or(100))
        .await?;
    Ok(Json(json!({ "items": items })))
}

/// 挂载 MCP 审计观测路由到 `/api/v1`。
pub fn mount_routes(router: axum::Router<AppState>) -> axum::Router<AppState> {
    router.route("/mcp/events", axum::routing::get(list_mcp_events))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_ignores_request_id_and_key_order() {
        let a = json!({ "workflow_id": "w1", "inputs": { "b": 2, "a": 1 }, "request_id": "r1" });
        let b = json!({ "request_id": "r2", "inputs": { "a": 1, "b": 2 }, "workflow_id": "w1" });
        let c = json!({ "workflow_id": "w2", "inputs": { "a": 1, "b": 2 } });
        assert_eq!(
            compute_request_fingerprint("trigger_run", &a),
            compute_request_fingerprint("trigger_run", &b)
        );
        assert_ne!(
            compute_request_fingerprint("trigger_run", &a),
            compute_request_fingerprint("trigger_run", &c)
        );
    }

    #[test]
    fn readonly_token_hides_write_tools_and_blocks_calls() {
        let ro = AuthUser {
            user_id: uuid::Uuid::new_v4(),
            email: "ro@example.com".into(),
            display_name: "RO".into(),
            platform_role: flow_domain::PlatformRole::User,
            token_project_id: None,
            token_scopes: Some(vec!["read".into()]),
        };
        assert!(!token_allows_writes(&ro));
        let mut tools = vec![
            json!({ "name": "list_runs", "inputSchema": { "type": "object", "properties": {} } }),
            json!({ "name": "trigger_run", "inputSchema": { "type": "object", "properties": {} } }),
        ];
        prepare_tool_list(&ro, &mut tools);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "list_runs");
    }

    #[test]
    fn validates_request_id_format() {
        assert_eq!(
            extract_request_id(&json!({ "request_id": "req-01:abc_2.3" })).unwrap(),
            Some("req-01:abc_2.3".into())
        );
        assert!(extract_request_id(&json!({ "request_id": "bad id spaces" })).is_err());
        assert!(extract_request_id(&json!({ "request_id": 123 })).is_err());
    }
}
