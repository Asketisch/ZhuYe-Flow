#![deny(warnings)]
//! 通知机器人通道（企微/飞书/钉钉/Webhook）与团队多人协作室接口。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{
    NotifyTemplateVars, PlatformRole, RbacAction, build_channel_payload, hmac_sha256_hex,
    render_notification_text,
};
use flow_protocol::CredentialScope;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct BotListQuery {
    pub project_id: Option<Uuid>,
    pub bot_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct CreateBotReq {
    pub project_id: Option<Uuid>,
    #[serde(default = "default_scope")]
    pub scope: String,
    pub channel: String,
    pub name: String,
    pub webhook_url: String,
    pub secret: Option<String>,
    #[serde(default)]
    pub event_types: Vec<String>,
    #[serde(default)]
    pub message_template: String,
    #[serde(default = "default_write_approval")]
    pub write_approval: String,
}

fn default_scope() -> String {
    "project".to_string()
}

fn default_write_approval() -> String {
    "confirm".to_string()
}

#[derive(Deserialize)]
pub struct CreateRoomReq {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub topic: String,
}

#[derive(Deserialize)]
pub struct PostRoomMessageReq {
    pub content: String,
    #[serde(default = "default_sender")]
    pub sender_type: String,
    #[serde(default)]
    pub refs: Value,
    #[serde(default)]
    pub artifacts: Value,
}

fn default_sender() -> String {
    "user".to_string()
}

pub async fn list_bots(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<BotListQuery>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state
        .storage
        .notifications()
        .list_bots(q.project_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_bot(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateBotReq>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(
        req.channel.as_str(),
        "wecom" | "feishu" | "dingtalk" | "webhook"
    ) {
        return Err(ApiError::BadRequest(
            "channel 仅支持 wecom / feishu / dingtalk / webhook".to_string(),
        ));
    }
    if req.scope == "project"
        && let Some(pid) = req.project_id
    {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if req.scope == "platform" && auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "仅管理员可创建平台级通知通道".to_string(),
        ));
    }

    let id = Uuid::new_v4();
    let scope = CredentialScope::ProjectShared;
    let url_sealed = state.vault.encrypt_hex(id, scope, req.webhook_url.trim())?;
    let sec_sealed = if let Some(s) = req.secret.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(state.vault.encrypt_hex(id, scope, s.trim())?)
    } else {
        None
    };
    let events = if req.event_types.is_empty() {
        json!(["run.waiting_approval", "run.failed", "run.succeeded"])
    } else {
        json!(req.event_types)
    };
    let row = state
        .storage
        .notifications()
        .create_bot(
            id,
            req.project_id,
            Some(auth.user_id),
            &req.scope,
            &req.channel,
            req.name.trim(),
            &url_sealed,
            sec_sealed.as_deref(),
            state.vault.key_version(),
            events,
            &req.message_template,
            &req.write_approval,
        )
        .await?;
    Ok(Json(json!(row)))
}

pub async fn delete_bot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let bot = state
        .storage
        .notifications()
        .get_bot(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("通知机器人不存在".to_string()))?;
    if let Some(pid) = bot.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if bot.owner_user_id != Some(auth.user_id)
        && auth.platform_role != PlatformRole::PlatformAdmin
    {
        return Err(ApiError::Forbidden("仅拥有者或管理员可删除该机器人".to_string()));
    }
    let ok = state.storage.notifications().delete_bot(id).await?;
    if !ok {
        return Err(ApiError::NotFound("通知机器人不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

/// 切换通知机器人启用/禁用状态。
pub async fn toggle_bot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let bot = state
        .storage
        .notifications()
        .get_bot(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("通知机器人不存在".to_string()))?;
    if let Some(pid) = bot.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("仅管理员可管理全局机器人".to_string()));
    }
    let updated = state
        .storage
        .notifications()
        .set_bot_enabled(id, !bot.enabled)
        .await?
        .ok_or_else(|| ApiError::NotFound("通知机器人不存在".to_string()))?;
    Ok(Json(json!(updated)))
}

pub async fn test_bot(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let bot = state
        .storage
        .notifications()
        .get_bot(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("通知机器人不存在".to_string()))?;
    if let Some(pid) = bot.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if bot.owner_user_id != Some(auth.user_id)
        && auth.platform_role != PlatformRole::PlatformAdmin
    {
        return Err(ApiError::Forbidden("仅拥有者或管理员可测试该机器人".to_string()));
    }
    let url = state.vault.decrypt_hex(
        bot.id,
        CredentialScope::ProjectShared,
        bot.key_version,
        &bot.webhook_url_sealed,
    )?;
    let vars = NotifyTemplateVars {
        event: "bot.test".to_string(),
        project: bot
            .project_id
            .map_or_else(|| "platform".to_string(), |p| p.to_string()),
        workflow: "test-notification".to_string(),
        run_id: "00000000".to_string(),
        status: "ok".to_string(),
        summary: "ZhuYe-Flow 通知通道连通性测试消息".to_string(),
        url: String::new(),
    };
    let text = render_notification_text(&bot.message_template, &vars);
    let payload = build_channel_payload(
        &bot.channel,
        "ZhuYe-Flow 通道测试",
        &text,
        json!({ "test": true }),
    );
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap_or_default();
    let mut req = http
        .post(&url)
        .header("Content-Type", "application/json")
        .body(bytes.clone());
    if let Some(sec_sealed) = &bot.secret_sealed
        && let Ok(sec) = state.vault.decrypt_hex(
            bot.id,
            CredentialScope::ProjectShared,
            bot.key_version,
            sec_sealed,
        )
    {
        let sig = hmac_sha256_hex(sec.as_bytes(), &bytes);
        req = req.header("X-ZhuYe-Signature", format!("sha256={sig}"));
    }

    let (status_str, code, resp_body) = match req.send().await {
        Ok(resp) => {
            let code = resp.status().as_u16() as i32;
            let ok = resp.status().is_success();
            let txt = resp.text().await.unwrap_or_default();
            (if ok { "sent" } else { "failed" }, Some(code), txt)
        }
        Err(err) => ("failed", None, err.to_string()),
    };

    let delivery = state
        .storage
        .notifications()
        .record_delivery(
            bot.id,
            bot.project_id,
            None,
            "bot.test",
            status_str,
            payload,
            code,
            &resp_body,
        )
        .await?;
    Ok(Json(json!(delivery)))
}

pub async fn list_deliveries(
    State(state): State<AppState>,
    _auth: AuthUser,
    Query(q): Query<BotListQuery>,
) -> Result<Json<Value>, ApiError> {
    let items = state
        .storage
        .notifications()
        .list_deliveries(q.bot_id, 50)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn list_rooms(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::ReadProject).await?;
    let items = state.storage.notifications().list_rooms(project_id).await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn create_room(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateRoomReq>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    if req.title.trim().is_empty() {
        return Err(ApiError::BadRequest("协作室标题不能为空".to_string()));
    }
    let room = state
        .storage
        .notifications()
        .create_room(
            project_id,
            req.title.trim(),
            req.description.trim(),
            req.topic.trim(),
            auth.user_id,
        )
        .await?;
    Ok(Json(json!(room)))
}

pub async fn list_room_messages(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(room_id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let items = state
        .storage
        .notifications()
        .list_room_messages(room_id)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn post_room_message(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(room_id): Path<Uuid>,
    Json(req): Json<PostRoomMessageReq>,
) -> Result<Json<Value>, ApiError> {
    if req.content.trim().is_empty() {
        return Err(ApiError::BadRequest("消息内容不能为空".to_string()));
    }
    let refs = if req.refs.is_array() {
        req.refs
    } else {
        json!([])
    };
    let artifacts = if req.artifacts.is_array() {
        req.artifacts
    } else {
        json!([])
    };
    let msg = state
        .storage
        .notifications()
        .add_room_message(
            room_id,
            Some(auth.user_id),
            &req.sender_type,
            req.content.trim(),
            refs,
            artifacts,
        )
        .await?;
    Ok(Json(json!(msg)))
}

/// 归档关闭团队协作室。
pub async fn delete_room(
    State(state): State<AppState>,
    auth: AuthUser,
    Path((project_id, room_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Value>, ApiError> {
    require_project_permission(&state, &auth, project_id, RbacAction::TriggerAndOperateRun).await?;
    let ok = state
        .storage
        .notifications()
        .delete_room(project_id, room_id)
        .await?;
    if !ok {
        return Err(ApiError::NotFound("协作室不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}
