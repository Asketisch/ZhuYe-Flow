#![deny(warnings)]
//! 审批证据包聚合接口与处理人范围校验辅助函数。

use axum::Json;
use axum::extract::{Path, State};
use flow_domain::{RbacAction, approval_allows_actor, build_approval_wait_reason};
use flow_protocol::{
    ApprovalEvidenceArtifact, ApprovalEvidenceSummary, GateResult, WorkflowSnapshot,
};
use flow_storage::ApprovalRow;
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, parse_project_role, require_project_permission};
use crate::error::ApiError;

/// 校验当前用户是否在审批记录指定的 `assignees`（`users`/`roles`）范围内。
///
/// 平台管理员与项目 Owner 具备兜底裁决权，防止误配角色导致流程永久锁死。
pub(crate) async fn ensure_approval_actor_allowed(
    state: &AppState,
    auth: &AuthUser,
    approval: &ApprovalRow,
) -> Result<(), ApiError> {
    let is_admin = crate::authz::require_platform_admin(auth).is_ok();
    let project_role = if let Some(pid) = approval.project_id {
        state
            .storage
            .projects()
            .get_member_role(pid, auth.user_id)
            .await?
            .and_then(|raw| parse_project_role(&raw))
    } else {
        None
    };
    if !approval_allows_actor(&approval.assignees, auth.user_id, project_role, is_admin) {
        return Err(ApiError::Forbidden(
            "当前审批已收窄指定处理角色或处理人，无权裁决此关口".to_string(),
        ));
    }
    Ok(())
}

/// 聚合单条审批/交互记录的内联证据包（停滞说明、流转去向、门禁 findings、预览产物与关联需求溯源）。
pub async fn get_approval_evidence(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<ApprovalEvidenceSummary>, ApiError> {
    let app = state
        .storage
        .approvals()
        .get_by_id(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("审批记录不存在".to_string()))?;

    if let Some(pid) = app.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }

    let run = state
        .storage
        .runs()
        .get_by_id(app.run_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("关联运行不存在".to_string()))?;
    let snap: WorkflowSnapshot = serde_json::from_value(run.workflow_snapshot.clone())
        .map_err(|e| ApiError::Internal(format!("快照解析失败: {e}")))?;

    let node_runs = state.storage.runs().list_node_runs(run.id).await?;
    let latest_nr = node_runs
        .iter()
        .filter(|nr| nr.node_id == app.node_id && !nr.is_finally)
        .max_by_key(|nr| nr.attempt);
    let gate_res: Option<GateResult> = latest_nr
        .and_then(|nr| nr.gate_result.clone())
        .and_then(|v| serde_json::from_value(v).ok());
    let turns_exhausted = gate_res.as_ref().is_some_and(|g| {
        let txt = format!(
            "{} {}",
            g.reason.to_lowercase(),
            g.action_required.as_deref().unwrap_or("").to_lowercase()
        );
        txt.contains("exhaust") || txt.contains("耗尽") || txt.contains("迭代上限")
    }) || app.prompt.contains("耗尽")
        || app.prompt.to_lowercase().contains("max_iterations");

    let explanation = build_approval_wait_reason(
        &snap.workflow,
        &app.node_id,
        &app.interaction_phase,
        app.reject_to.as_deref(),
        turns_exhausted,
    );

    let all_artifacts = state.storage.artifacts().list_for_run(run.id, true).await?;
    let mut artifacts: Vec<ApprovalEvidenceArtifact> = all_artifacts
        .into_iter()
        .filter(|a| !a.is_stale)
        .take(20)
        .map(|a| {
            let mt = a.media_type.to_ascii_lowercase();
            let path_lc = a.relative_path.to_ascii_lowercase();
            let is_html =
                mt.contains("html") || path_lc.ends_with(".html") || path_lc.ends_with(".htm");
            let content_kind = if is_html {
                "html"
            } else if mt.starts_with("image/")
                || [".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg"]
                    .iter()
                    .any(|ext| path_lc.ends_with(ext))
            {
                "image"
            } else if mt.starts_with("video/")
                || [".mp4", ".webm", ".mov"]
                    .iter()
                    .any(|ext| path_lc.ends_with(ext))
            {
                "video"
            } else if mt.starts_with("text/")
                || [".md", ".txt", ".log", ".json"]
                    .iter()
                    .any(|ext| path_lc.ends_with(ext))
            {
                "text"
            } else {
                "other"
            };
            ApprovalEvidenceArtifact {
                id: a.id,
                name: a.name,
                relative_path: a.relative_path,
                media_type: a.media_type,
                size_bytes: a.size_bytes,
                is_html_preview: is_html,
                content_kind: Some(content_kind.to_string()),
                preview_url: format!("/api/v1/artifacts/{}/preview", a.id),
            }
        })
        .collect();
    // 本节点产出优先排在前面，便于审批人首屏查看证据。
    let node_id_ref = app.node_id.clone();
    artifacts.sort_by_key(|a| {
        if a.relative_path.contains(&node_id_ref) || a.name.contains(&node_id_ref) {
            0
        } else {
            1
        }
    });

    let preview_url = state
        .storage
        .previews_mrs()
        .get_preview_by_run(run.id)
        .await?
        .filter(|p| p.status != "stopped")
        .map(|_| format!("/api/v1/runs/{}/preview/site/", run.id));

    let (source_issue_seq, clarification_comment_count) = if let Some(iid) = run.issue_id {
        let seq = state
            .storage
            .issues()
            .get_by_id(iid)
            .await?
            .map(|i| i.seq_num);
        let cnt = state.storage.issues().list_comments(iid).await?.len();
        (seq, Some(cnt))
    } else {
        (None, None)
    };

    let has_workspace_diff = run.repository_id.is_some() || run.work_branch.is_some();
    let git_head_sha = latest_nr.and_then(|nr| nr.git_head_sha.clone());
    let has_visual_proof = preview_url.is_some()
        || artifacts.iter().any(|a| {
            matches!(
                a.content_kind.as_deref(),
                Some("html") | Some("image") | Some("video")
            )
        });
    let gate_decision = gate_res
        .as_ref()
        .map(|g| format!("{:?}", g.decision).to_ascii_lowercase());
    let gate_has_failure = turns_exhausted
        || gate_decision
            .as_deref()
            .is_some_and(|d| d.contains("fail") || d.contains("reject") || d.contains("block"));
    let gate_passed = gate_decision
        .as_deref()
        .is_some_and(|d| d.contains("pass") || d.contains("allow") || d.contains("approve"));
    let proof_status = if gate_has_failure {
        "failed"
    } else if has_visual_proof || gate_passed {
        "verified"
    } else if has_workspace_diff || app.interaction_kind == "approval" {
        "missing"
    } else {
        "verified"
    };

    Ok(Json(ApprovalEvidenceSummary {
        approval_id: app.id,
        run_id: run.id,
        node_id: app.node_id,
        node_title: explanation.node_title,
        run_status: run.status,
        workflow_name: snap.workflow.name,
        interaction_kind: app.interaction_kind,
        interaction_phase: app.interaction_phase,
        wait_reason: explanation.wait_reason,
        upstream_nodes: explanation.upstream_nodes,
        next_on_approve: explanation.next_on_approve,
        next_on_reject: explanation.next_on_reject,
        turns_exhausted,
        proof_status: Some(proof_status.to_string()),
        gate_summary: gate_res.as_ref().and_then(|g| g.summary.clone()),
        gate_findings: gate_res.map(|g| g.findings).unwrap_or_default(),
        artifacts,
        preview_url,
        source_issue_seq,
        clarification_comment_count,
        has_workspace_diff,
        git_head_sha,
        work_branch: run.work_branch,
    }))
}
