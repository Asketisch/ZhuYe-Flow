#![deny(warnings)]
//! 全 Agent 模型端点配置（三级作用域 + 密文 API Key）与在线拉取模型清单接口。

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use flow_domain::{
    RbacAction, allow_private_http_from_env, build_models_list_url,
    default_api_protocol_for_executor, mask_secret_preview, normalize_model_ids,
    parse_models_list_response, validate_outbound_url_static,
};
use flow_protocol::{
    CredentialScope, ExecutorDescriptor, ExecutorModelConfigSummary, ExecutorModelOption,
    FetchExecutorModelsReq, FetchExecutorModelsResp, ModelApiProtocol,
    UpsertExecutorModelConfigReq,
};
use flow_storage::UpsertExecutorConfigParams;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::outbound_http::{
    read_text_limited, safe_http_client_for_url, validate_outbound_url_pinned_with_policy,
};

#[derive(Deserialize, Default)]
pub struct ListExecutorConfigsQuery {
    pub project_id: Option<Uuid>,
}

/// 挂载执行器模型端点配置相关路由至 `/api/v1`。
pub fn mount_routes(router: Router<AppState>) -> Router<AppState> {
    router
        .route(
            "/executor-configs",
            get(list_executor_configs).put(upsert_executor_config),
        )
        .route("/executor-configs/{id}", delete(delete_executor_config))
        .route(
            "/executor-configs/fetch-models",
            post(fetch_executor_models),
        )
}

fn parse_scope(raw: &str) -> Result<CredentialScope, ApiError> {
    match raw.trim() {
        "user_personal" => Ok(CredentialScope::UserPersonal),
        "project_shared" => Ok(CredentialScope::ProjectShared),
        "platform_shared" => Ok(CredentialScope::PlatformShared),
        other => Err(ApiError::BadRequest(format!("不支持的配置作用域: {other}"))),
    }
}

fn resolve_protocol(raw: Option<&str>, executor_id: &str) -> Result<ModelApiProtocol, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => ModelApiProtocol::parse_str(s)
            .ok_or_else(|| ApiError::BadRequest(format!("不支持的 api_protocol: {s}"))),
        None => Ok(default_api_protocol_for_executor(executor_id)),
    }
}

/// 校验非管理员的 `base_url` 静态 SSRF 策略（平台管理员允许配置本地 Ollama/内网网关）。
fn validate_base_url_for_actor(auth: &AuthUser, raw_url: &str) -> Result<(), ApiError> {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let is_admin = crate::authz::require_platform_admin(auth).is_ok();
    let allow_private = is_admin || allow_private_http_from_env();
    validate_outbound_url_static(trimmed, allow_private).map_err(ApiError::BadRequest)
}

pub async fn list_executor_configs(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<ListExecutorConfigsQuery>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = match (auth.token_project_id, q.project_id) {
        (Some(bound), Some(req_pid)) if bound != req_pid => {
            return Err(ApiError::Forbidden(
                "当前 Token 仅绑定至指定项目".to_string(),
            ));
        }
        (Some(bound), _) => Some(bound),
        (None, req_pid) => req_pid,
    };
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state
        .storage
        .executor_configs()
        .list_visible_for_user(auth.user_id, effective_pid)
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn upsert_executor_config(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<UpsertExecutorModelConfigReq>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let executor_id = req.executor_id.trim().to_ascii_lowercase();
    if executor_id.is_empty() || executor_id.len() > 64 {
        return Err(ApiError::BadRequest(
            "executor_id 不能为空且长度不得超过 64".to_string(),
        ));
    }
    let scope = parse_scope(&req.scope)?;
    let (owner_uid, proj_id) = match scope {
        CredentialScope::UserPersonal => (Some(auth.user_id), None),
        CredentialScope::ProjectShared => {
            let pid = req
                .project_id
                .ok_or_else(|| ApiError::BadRequest("项目级配置必须指定 project_id".to_string()))?;
            require_project_permission(&state, &auth, pid, RbacAction::ManageProjectCredentials)
                .await?;
            (None, Some(pid))
        }
        CredentialScope::PlatformShared => {
            crate::authz::require_platform_admin(&auth)?;
            (None, None)
        }
    };
    let protocol = resolve_protocol(req.api_protocol.as_deref(), &executor_id)?;
    let base_url = req.base_url.trim();
    validate_base_url_for_actor(&auth, base_url)?;

    let existing = state
        .storage
        .executor_configs()
        .find_by_scope_and_executor(scope.as_str(), owner_uid, proj_id, &executor_id)
        .await?;

    // 修复原因：更新时复用既有记录主键作为 Vault AES-GCM AAD，避免主键变更导致密文无法解密。
    let cfg_id = existing.as_ref().map_or_else(Uuid::new_v4, |r| r.id);
    let incoming_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let (enc_key, key_ver, preview) = if req.clear_api_key {
        (None, state.vault.key_version(), String::new())
    } else if let Some(raw_key) = incoming_key {
        let sealed = state.vault.encrypt(cfg_id, scope, raw_key.as_bytes())?;
        (
            Some(sealed),
            state.vault.key_version(),
            mask_secret_preview(raw_key),
        )
    } else if let Some(prev) = existing {
        (
            prev.encrypted_api_key,
            prev.key_version,
            prev.api_key_preview,
        )
    } else {
        (None, state.vault.key_version(), String::new())
    };

    let models = normalize_model_ids(&req.models);
    let row = state
        .storage
        .executor_configs()
        .upsert(UpsertExecutorConfigParams {
            id: cfg_id,
            scope: scope.as_str(),
            owner_user_id: owner_uid,
            project_id: proj_id,
            executor_id: &executor_id,
            api_protocol: protocol.as_str(),
            base_url,
            encrypted_api_key: enc_key.as_deref(),
            key_version: key_ver,
            api_key_preview: &preview,
            default_model: req.default_model.trim(),
            models: &models,
            enabled: req.enabled,
        })
        .await?;

    let _ = state
        .storage
        .ops()
        .record_audit(
            Some(auth.user_id),
            proj_id,
            "executor_config.upserted",
            "executor_config",
            &row.id.to_string(),
            json!({
                "scope": scope.as_str(),
                "executor_id": row.executor_id,
                "api_protocol": row.api_protocol,
                "has_api_key": row.has_api_key,
            }),
        )
        .await;

    Ok(Json(json!(row)))
}

pub async fn delete_executor_config(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    crate::authz::require_jwt_session(&auth)?;
    let existing = state
        .storage
        .executor_configs()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("模型配置不存在".to_string()))?;

    match existing.scope.as_str() {
        "user_personal" => {
            if existing.owner_user_id != Some(auth.user_id)
                && crate::authz::require_platform_admin(&auth).is_err()
            {
                return Err(ApiError::Forbidden("无权删除他人个人模型配置".to_string()));
            }
        }
        "project_shared" => {
            let pid = existing
                .project_id
                .ok_or_else(|| ApiError::Internal("配置缺失 project_id".to_string()))?;
            require_project_permission(&state, &auth, pid, RbacAction::ManageProjectCredentials)
                .await?;
        }
        "platform_shared" => {
            crate::authz::require_platform_admin(&auth)?;
        }
        _ => return Err(ApiError::Forbidden("未知配置作用域，拒绝删除".to_string())),
    }

    let deleted = state.storage.executor_configs().delete(id).await?;
    Ok(Json(json!({ "deleted": deleted })))
}

/// 在线调用目标模型服务的 `/models`（或 Ollama `/api/tags`）拉取可用模型列表。
pub async fn fetch_executor_models(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<FetchExecutorModelsReq>,
) -> Result<Json<FetchExecutorModelsResp>, ApiError> {
    let mut stored_row = None;
    let mut saved_key: Option<String> = None;
    if let Some(cid) = req.config_id {
        let row = state
            .storage
            .executor_configs()
            .get_by_id(cid)
            .await?
            .ok_or_else(|| ApiError::NotFound("指定的模型配置不存在".to_string()))?;
        let scope = parse_scope(&row.scope)?;
        match scope {
            CredentialScope::UserPersonal => {
                if row.owner_user_id != Some(auth.user_id)
                    && crate::authz::require_platform_admin(&auth).is_err()
                {
                    return Err(ApiError::Forbidden("无权访问他人个人模型配置".to_string()));
                }
            }
            CredentialScope::ProjectShared => {
                let pid = row
                    .project_id
                    .ok_or_else(|| ApiError::Internal("配置缺失 project_id".to_string()))?;
                require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
            }
            CredentialScope::PlatformShared => {}
        }
        if let Some(ref enc) = row.encrypted_api_key {
            let bytes = state.vault.decrypt(row.id, scope, row.key_version, enc)?;
            saved_key = String::from_utf8(bytes)
                .ok()
                .filter(|s| !s.trim().is_empty());
        }
        stored_row = Some(row);
    }

    let executor_id = req
        .executor_id
        .as_deref()
        .or_else(|| stored_row.as_ref().map(|r| r.executor_id.as_str()))
        .unwrap_or("zhuye");
    let proto_raw = req
        .api_protocol
        .as_deref()
        .or_else(|| stored_row.as_ref().map(|r| r.api_protocol.as_str()));
    let protocol = resolve_protocol(proto_raw, executor_id)?;

    let raw_base = req
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| stored_row.as_ref().map(|r| r.base_url.as_str()))
        .unwrap_or("");
    let endpoint_url = build_models_list_url(protocol, raw_base).map_err(ApiError::BadRequest)?;

    let is_admin = crate::authz::require_platform_admin(&auth).is_ok();
    let allow_private = is_admin || allow_private_http_from_env();
    let pinned = validate_outbound_url_pinned_with_policy(&endpoint_url, allow_private)
        .await
        .map_err(ApiError::BadRequest)?;
    let client =
        safe_http_client_for_url(12, &endpoint_url, &pinned).map_err(ApiError::BadRequest)?;

    let effective_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or(saved_key);

    let mut request = client.get(&endpoint_url);
    if let Some(ref key) = effective_key {
        request = match protocol {
            ModelApiProtocol::OpenaiCompat | ModelApiProtocol::Ollama => request.bearer_auth(key),
            ModelApiProtocol::Anthropic => request
                .header("x-api-key", key)
                .header("anthropic-version", "2023-06-01"),
            ModelApiProtocol::Google => request.header("x-goog-api-key", key),
        };
    } else if protocol == ModelApiProtocol::Anthropic {
        request = request.header("anthropic-version", "2023-06-01");
    }

    let redact_key = |msg: String| -> String {
        if let Some(ref k) = effective_key
            && !k.is_empty()
        {
            msg.replace(k, &mask_secret_preview(k))
        } else {
            msg
        }
    };

    let resp = request.send().await.map_err(|e| {
        ApiError::BadRequest(format!(
            "请求模型清单端点失败: {}",
            redact_key(e.to_string())
        ))
    })?;
    let status = resp.status();
    let (body, _truncated) = read_text_limited(resp, 2 * 1024 * 1024)
        .await
        .map_err(|e| ApiError::BadRequest(redact_key(e)))?;
    if !status.is_success() {
        let excerpt: String = body.chars().take(240).collect();
        return Err(ApiError::BadRequest(format!(
            "远端模型清单返回 HTTP {status}: {}",
            redact_key(excerpt)
        )));
    }

    let models = parse_models_list_response(protocol, &body).map_err(ApiError::BadRequest)?;
    let mut persisted = false;
    if req.persist
        && let Some(ref row) = stored_row
    {
        // 仅允许具备写权限的调用者持久化刷新模型缓存
        let can_write = match row.scope.as_str() {
            "user_personal" => row.owner_user_id == Some(auth.user_id) || is_admin,
            "project_shared" => match row.project_id {
                Some(pid) => require_project_permission(
                    &state,
                    &auth,
                    pid,
                    RbacAction::ManageProjectCredentials,
                )
                .await
                .is_ok(),
                None => false,
            },
            "platform_shared" => is_admin,
            _ => false,
        };
        if can_write {
            let ids: Vec<String> = models.iter().map(|m| m.id.clone()).collect();
            persisted = state
                .storage
                .executor_configs()
                .update_cached_models(row.id, &ids)
                .await?;
        }
    }

    let count = models.len();
    Ok(Json(FetchExecutorModelsResp {
        protocol: protocol.as_str().to_string(),
        endpoint_url,
        models,
        count,
        persisted,
    }))
}

/// 将用户可见的三级 `executor_model_configs` 按优先级合并进 `ExecutorDescriptor` 目录。
pub(crate) fn merge_configs_into_catalog(
    catalog: &mut [ExecutorDescriptor],
    configs: &[ExecutorModelConfigSummary],
) {
    for item in catalog {
        // `configs` 已按 平台 -> 项目 -> 个人 升序排序，逐条覆写后保留最高优先级启用配置
        for cfg in configs
            .iter()
            .filter(|c| c.enabled && c.executor_id.eq_ignore_ascii_case(&item.id))
        {
            item.configured = true;
            item.credential_source = cfg.scope.clone();
            item.config_scope = Some(cfg.scope.clone());
            item.api_protocol = Some(cfg.api_protocol.clone());
            if !cfg.base_url.trim().is_empty() {
                item.base_url = Some(cfg.base_url.clone());
            }
            if cfg.has_api_key {
                item.has_api_key = true;
                item.api_key_preview = Some(cfg.api_key_preview.clone());
            }
            if !cfg.default_model.trim().is_empty() {
                item.default_model = Some(cfg.default_model.clone());
            }
            if cfg.models_fetched_at.is_some() {
                item.models_fetched_at = cfg.models_fetched_at;
            }
            let efforts = item.effort_levels.clone();
            for mid in &cfg.models {
                if !item.models.iter().any(|m| m.id == *mid) {
                    item.models.push(ExecutorModelOption {
                        id: mid.clone(),
                        label: mid.clone(),
                        reasoning_efforts: efforts.clone(),
                        is_default: false,
                    });
                }
            }
            if !cfg.default_model.trim().is_empty() {
                if !item.models.iter().any(|m| m.id == cfg.default_model) {
                    item.models.insert(
                        0,
                        ExecutorModelOption {
                            id: cfg.default_model.clone(),
                            label: cfg.default_model.clone(),
                            reasoning_efforts: efforts,
                            is_default: true,
                        },
                    );
                }
                for m in &mut item.models {
                    m.is_default = m.id == cfg.default_model;
                }
            }
        }
    }
}
