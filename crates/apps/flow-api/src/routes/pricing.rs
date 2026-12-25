//! 模型费率卡管理与成本核算投影接口。
//!
//! - 费率卡维护（写入限平台管理员）：`/pricing`；
//! - 成本核算报告（项目成员可读）：`/analytics/cost-report`，
//!   口径为"上报金额优先，费率卡公价回退，未命中仅计数"。

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{RbacAction, UsageSlice};
use serde::Deserialize;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

#[derive(Deserialize)]
pub struct CostReportQuery {
    pub project_id: Option<Uuid>,
    pub days: Option<i32>,
}

/// 费率卡条目写入请求（生效时点缺省为当前时刻）。
#[derive(Deserialize)]
pub struct CreatePricingReq {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub input_per_m_usd: f64,
    #[serde(default)]
    pub output_per_m_usd: f64,
    #[serde(default)]
    pub cache_read_per_m_usd: f64,
    #[serde(default)]
    pub cache_write_per_m_usd: f64,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub effective_from: Option<String>,
}

/// 列出全部费率卡条目。
pub async fn list_pricing(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = auth;
    let items = state.storage.pricing().list_pricing().await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

/// 新增一条费率（平台管理员）。
pub async fn create_pricing(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreatePricingReq>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let provider = req.provider.trim().to_string();
    let model = req.model.trim().to_string();
    if provider.is_empty() || model.is_empty() {
        return Err(ApiError::BadRequest(
            "provider 与 model 不能为空".to_string(),
        ));
    }
    for price in [
        req.input_per_m_usd,
        req.output_per_m_usd,
        req.cache_read_per_m_usd,
        req.cache_write_per_m_usd,
    ] {
        if !price.is_finite() || price < 0.0 {
            return Err(ApiError::BadRequest("费率必须为非负有限数值".to_string()));
        }
    }
    let entry = flow_domain::ModelPricing {
        id: None,
        provider,
        model,
        input_per_m_usd: req.input_per_m_usd,
        output_per_m_usd: req.output_per_m_usd,
        cache_read_per_m_usd: req.cache_read_per_m_usd,
        cache_write_per_m_usd: req.cache_write_per_m_usd,
        currency: req
            .currency
            .filter(|c| !c.trim().is_empty())
            .unwrap_or_else(|| "USD".to_string()),
        source: req
            .source
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "public".to_string()),
        note: req.note.unwrap_or_default(),
        effective_from: req.effective_from.clone().unwrap_or_default(),
    };
    // 生效时点缺省取当前时刻（RFC3339，供费率匹配做字典序比较）。
    let entry = if entry.effective_from.is_empty() {
        flow_domain::ModelPricing {
            effective_from: chrono::Utc::now().to_rfc3339(),
            ..entry
        }
    } else {
        entry
    };
    let created = state
        .storage
        .pricing()
        .create_pricing(&entry, Some(auth.user_id))
        .await?;
    Ok(Json(serde_json::json!(created)))
}

/// 删除一条费率（平台管理员）。
pub async fn delete_pricing(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::authz::require_platform_admin(&auth)?;
    let ok = state
        .storage
        .pricing()
        .delete_pricing(id, Some(auth.user_id))
        .await?;
    if !ok {
        return Err(ApiError::NotFound("费率条目不存在".to_string()));
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// 成本核算报告：按 `(provider, model)` 汇总 Run 节点与 AI 会话用量并投影成本。
pub async fn get_cost_report(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<CostReportQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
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
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let repo = state.storage.pricing();
    let pricing_rows = repo.list_pricing().await?;
    let table = flow_domain::PricingTable::new(pricing_rows);
    let slices: Vec<UsageSlice> = repo.usage_by_model(effective_pid, days).await?;
    let at = chrono::Utc::now().to_rfc3339();
    let report = flow_domain::build_cost_report(&slices, &table, &at);
    Ok(Json(serde_json::json!({
        "days": days,
        "project_id": q.project_id,
        "report": report,
        // 费率卡条目数（含通配条目），提示口径覆盖情况。
        "rate_card_size": table.entries().len(),
    })))
}
