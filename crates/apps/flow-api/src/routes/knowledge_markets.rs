#![deny(warnings)]
//! 知识库连接器管理、检索代理、MCP 市场与 SkillHub 技能商店接口。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::RbacAction;
use flow_protocol::{CredentialScope, McpServerSpec, McpTransport, SkillSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;
use crate::routes::catalog::validate_mcp_transport_policy;

#[derive(Deserialize)]
pub struct KnowledgeListQuery {
    pub project_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub struct CreateKnowledgeReq {
    #[serde(default = "default_proj_scope")]
    pub scope: String,
    pub project_id: Option<Uuid>,
    pub provider: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub kb_id: String,
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default)]
    pub config: Value,
}

fn default_proj_scope() -> String {
    "project".to_string()
}

#[derive(Deserialize)]
pub struct KnowledgeSearchReq {
    pub project_id: Option<Uuid>,
    pub connector_id: Option<Uuid>,
    pub query: String,
    #[serde(default = "default_limit_10")]
    pub limit: usize,
}

fn default_limit_10() -> usize {
    10
}

#[derive(Deserialize)]
pub struct MarketQuery {
    pub q: Option<String>,
}

#[derive(Deserialize)]
pub struct InstallMarketReq {
    pub project_id: Option<Uuid>,
    pub slug: Option<String>,
}

pub async fn list_knowledge_connectors(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<KnowledgeListQuery>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let rows = state
        .storage
        .knowledge()
        .list_connectors(effective_pid, Some(auth.user_id))
        .await?;
    let items: Vec<_> = rows.iter().map(|r| r.summary()).collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn create_knowledge_connector(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateKnowledgeReq>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(
        req.provider.as_str(),
        "weknora" | "obsidian" | "notion" | "siyuan" | "feishu" | "local" | "mcp"
    ) {
        return Err(ApiError::BadRequest("不支持的知识库 provider".to_string()));
    }
    let (norm_scope, eff_project_id, cred_scope) = match req.scope.as_str() {
        "project" => {
            let pid = req.project_id.ok_or_else(|| {
                ApiError::BadRequest("项目级知识库连接必须指定 project_id".to_string())
            })?;
            require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog)
                .await?;
            ("project", Some(pid), CredentialScope::ProjectShared)
        }
        "user" | "personal" => ("personal", None, CredentialScope::UserPersonal),
        "platform" => {
            crate::authz::require_platform_admin(&auth)?;
            ("platform", None, CredentialScope::PlatformShared)
        }
        _ => {
            return Err(ApiError::BadRequest(
                "scope 仅支持 personal/user/project/platform".to_string(),
            ));
        }
    };

    // 修复原因：先生成固定主键 ID 并以同一 ID 作为 AES-GCM AAD 与表主键，彻底消除解密 AAD 错配。
    let conn_id = Uuid::new_v4();
    let sealed = if let Some(tok) = req.api_token.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(state.vault.encrypt_hex(conn_id, cred_scope, tok.trim())?)
    } else {
        None
    };

    let row = state
        .storage
        .knowledge()
        .create_connector_with_id(
            conn_id,
            norm_scope,
            eff_project_id,
            Some(auth.user_id),
            &req.provider,
            req.name.trim(),
            req.description.trim(),
            req.base_url.trim(),
            req.kb_id.trim(),
            if req.config.is_object() {
                req.config
            } else {
                json!({})
            },
            sealed.as_deref(),
            state.vault.key_version(),
        )
        .await?;
    Ok(Json(json!(row.summary())))
}

async fn authorize_connector_manage(
    state: &AppState,
    auth: &AuthUser,
    conn: &flow_storage::KnowledgeConnectorRow,
) -> Result<(), ApiError> {
    match conn.scope.as_str() {
        "project" => {
            let pid = conn
                .project_id
                .ok_or_else(|| ApiError::Forbidden("连接器缺少项目归属".to_string()))?;
            require_project_permission(state, auth, pid, RbacAction::EditWorkflowAndCatalog).await
        }
        "personal" | "user" => {
            if conn.owner_user_id == Some(auth.user_id)
                || crate::authz::require_platform_admin(auth).is_ok()
            {
                Ok(())
            } else {
                Err(ApiError::Forbidden(
                    "仅拥有者或管理员可管理个人连接器".to_string(),
                ))
            }
        }
        _ => crate::authz::require_platform_admin(auth),
    }
}

pub async fn check_knowledge_connector(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let conn = state
        .storage
        .knowledge()
        .get_connector(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("知识库连接器不存在".to_string()))?;
    authorize_connector_manage(&state, &auth, &conn).await?;

    let status = if conn.base_url.is_empty() || conn.provider == "local" {
        "healthy"
    } else if conn.base_url.starts_with("http://") || conn.base_url.starts_with("https://") {
        let pinned = crate::outbound_http::validate_outbound_url_pinned(&conn.base_url)
            .await
            .map_err(ApiError::BadRequest)?;
        let client = crate::outbound_http::safe_http_client_for_url(3, &conn.base_url, &pinned)
            .map_err(ApiError::BadRequest)?;
        if client.get(&conn.base_url).send().await.is_ok() {
            "healthy"
        } else {
            "unreachable"
        }
    } else {
        "configured"
    };

    state
        .storage
        .knowledge()
        .update_check_status(id, status)
        .await?;
    Ok(Json(json!({ "id": id, "status": status })))
}

pub async fn toggle_knowledge_connector(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let conn = state
        .storage
        .knowledge()
        .get_connector(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("连接器不存在".to_string()))?;
    authorize_connector_manage(&state, &auth, &conn).await?;
    state
        .storage
        .knowledge()
        .set_enabled(id, !conn.enabled)
        .await?;
    Ok(Json(json!({ "id": id, "enabled": !conn.enabled })))
}

pub async fn delete_knowledge_connector(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let conn = state
        .storage
        .knowledge()
        .get_connector(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("连接器不存在".to_string()))?;
    authorize_connector_manage(&state, &auth, &conn).await?;
    let ok = state.storage.knowledge().delete_connector(id).await?;
    if !ok {
        return Err(ApiError::NotFound("连接器不存在".to_string()));
    }
    Ok(Json(json!({ "deleted": true })))
}

pub async fn search_knowledge(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<KnowledgeSearchReq>,
) -> Result<Json<Value>, ApiError> {
    if req.query.trim().is_empty() {
        return Err(ApiError::BadRequest("检索关键词不能为空".to_string()));
    }
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    Err(ApiError::NotImplemented(
        "外部知识库真实检索 provider 尚未接入，为避免返回伪造评分命中，当前已拒绝模拟检索"
            .to_string(),
    ))
}

#[derive(Deserialize, Default)]
pub struct KnowledgeUsageQuery {
    pub project_id: Option<Uuid>,
    pub connector_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn list_knowledge_usage(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<KnowledgeUsageQuery>,
) -> Result<Json<Value>, ApiError> {
    let effective_pid = q.project_id.or(auth.token_project_id);
    if let Some(pid) = effective_pid {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let items = state
        .storage
        .knowledge()
        .list_usage_filtered(effective_pid, q.connector_id, q.limit.unwrap_or(50))
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn list_mcp_market(_auth: AuthUser, Query(q): Query<MarketQuery>) -> Json<Value> {
    let filter = q.q.unwrap_or_default().to_ascii_lowercase();
    let catalog = vec![
        json!({ "slug": "github", "name": "GitHub Official MCP", "category": "development", "transport": "http", "url": "https://api.githubcopilot.com/mcp/", "description": "读写 GitHub Issue、PR 与代码仓库。", "tags": ["git", "code", "pr"], "official": true }),
        json!({ "slug": "filesystem", "name": "Filesystem MCP", "category": "workspace", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "."], "description": "安全边界内读写本地工作区文件与目录树。", "tags": ["files", "io"], "official": true }),
        json!({ "slug": "postgres", "name": "PostgreSQL ReadOnly MCP", "category": "data", "transport": "stdio", "command": "npx", "args": ["-y", "@modelcontextprotocol/server-postgres"], "description": "Schema 探索与只读 SQL 分析诊断。", "tags": ["sql", "db"], "official": true }),
        json!({ "slug": "playwright", "name": "Playwright Browser MCP", "category": "qa", "transport": "stdio", "command": "npx", "args": ["-y", "@playwright/mcp@latest"], "description": "端到端无头浏览器回归与截图取证。", "tags": ["browser", "e2e"], "official": true }),
        json!({ "slug": "context7", "name": "Context7 Docs MCP", "category": "docs", "transport": "stdio", "command": "npx", "args": ["-y", "@upstash/context7-mcp"], "description": "实时拉取最新版框架与 SDK 官方文档。", "tags": ["docs", "sdk"], "official": true }),
    ];
    let items: Vec<_> = catalog
        .into_iter()
        .filter(|it| filter.is_empty() || it.to_string().to_ascii_lowercase().contains(&filter))
        .collect();
    Json(json!({ "items": items }))
}

pub async fn install_mcp_market(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(slug): Path<String>,
    Json(req): Json<InstallMarketReq>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let spec = match slug.as_str() {
        "github" => McpServerSpec {
            key: "github".to_string(),
            name: "GitHub Official MCP".to_string(),
            transport: McpTransport::StreamableHttp {
                url: "https://api.githubcopilot.com/mcp/".to_string(),
                headers: BTreeMap::new(),
            },
        },
        "filesystem" => McpServerSpec {
            key: "filesystem".to_string(),
            name: "Filesystem MCP".to_string(),
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-filesystem".to_string(),
                    ".".to_string(),
                ],
                env: BTreeMap::new(),
            },
        },
        "postgres" => McpServerSpec {
            key: "postgres".to_string(),
            name: "PostgreSQL ReadOnly MCP".to_string(),
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    "@modelcontextprotocol/server-postgres".to_string(),
                ],
                env: BTreeMap::new(),
            },
        },
        "playwright" => McpServerSpec {
            key: "playwright".to_string(),
            name: "Playwright Browser MCP".to_string(),
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec!["-y".to_string(), "@playwright/mcp@latest".to_string()],
                env: BTreeMap::new(),
            },
        },
        "context7" => McpServerSpec {
            key: "context7".to_string(),
            name: "Context7 Docs MCP".to_string(),
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec!["-y".to_string(), "@upstash/context7-mcp".to_string()],
                env: BTreeMap::new(),
            },
        },
        // 仅允许安装白名单内的官方 MCP 市场模板，防止经任意 slug 构造未审计 npx 包执行命令。
        other => {
            return Err(ApiError::BadRequest(format!(
                "不支持的 MCP 市场模板 `{other}`"
            )));
        }
    };
    validate_mcp_transport_policy(&auth, &spec.transport)?;
    let row = state
        .storage
        .catalog()
        .upsert_mcp(req.project_id, &spec, req.project_id.is_none())
        .await?;
    Ok(Json(json!(row)))
}

pub async fn list_skillhub(_auth: AuthUser, Query(q): Query<MarketQuery>) -> Json<Value> {
    let filter = q.q.unwrap_or_default().to_ascii_lowercase();
    let skills = vec![
        json!({ "slug": "rust-audit", "name": "Rust Security & Clippy Audit", "version": "1.2.0", "downloads": 1840, "score": 4.9, "description": "自动审计 Rust crate 层级依赖、unsafe 与 lint 合规性。", "tags": ["rust", "security"] }),
        json!({ "slug": "tdd-loop", "name": "TDD Verification Loop", "version": "2.0.1", "downloads": 2610, "score": 4.9, "description": "红绿重构循环驱动单测与集成测试门禁。", "tags": ["tdd", "testing"] }),
        json!({ "slug": "frontend-a11y", "name": "React Accessibility & UX Review", "version": "1.1.0", "downloads": 920, "score": 4.7, "description": "针对 React 界面对比度、键盘可达性与响应式排版审查。", "tags": ["react", "ui"] }),
        json!({ "slug": "sql-perf", "name": "PostgreSQL Index & Query Plan", "version": "1.4.0", "downloads": 1430, "score": 4.8, "description": "分析慢查询执行计划并输出安全幂等 SQL 迁移脚本。", "tags": ["postgres", "sql"] }),
        json!({ "slug": "release-notes", "name": "Semantic Release & Changelog", "version": "1.0.3", "downloads": 1150, "score": 4.8, "description": "自动整理 Git 提交历史生成双语发布说明与风险评估。", "tags": ["release", "git"] }),
    ];
    let items: Vec<_> = skills
        .into_iter()
        .filter(|it| filter.is_empty() || it.to_string().to_ascii_lowercase().contains(&filter))
        .collect();
    Json(json!({ "items": items, "source": "zhuye_skillhub_builtin" }))
}

pub async fn install_skillhub(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<InstallMarketReq>,
) -> Result<Json<Value>, ApiError> {
    let slug = req
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::BadRequest("缺少 slug".to_string()))?;
    if let Some(pid) = req.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else {
        crate::authz::require_platform_admin(&auth)?;
    }
    let (name, content, checklist) = match slug {
        "rust-audit" => (
            "Rust Security & Clippy Audit",
            "# Rust Security & Clippy Audit\n\n## 核心准则\n1. 严格检查工作区依赖边界与 `#![deny(warnings)]` 合规性。\n2. 排查新增 `.unwrap()` / `unsafe` 块并给出边界防御理由。\n3. 执行 `cargo clippy --workspace --all-targets` 与单元测试闭环。\n",
            "- [ ] 无跨层越界依赖\n- [ ] Clippy 零警告通过\n- [ ] 单文件行数 <= 500 行\n",
        ),
        "tdd-loop" => (
            "TDD Verification Loop",
            "# TDD Verification Loop\n\n## 红绿重构循环\n1. 先编写复现缺陷或定义契约的失败测试。\n2. 仅实现满足测试所需的最小高内聚代码。\n3. 运行全量单元与集成测试，确认零跳过、零弱化断言。\n",
            "- [ ] 失败测试先红\n- [ ] 最小实现变绿\n- [ ] 无跳过/删减断言\n",
        ),
        "frontend-a11y" => (
            "React Accessibility & UX Review",
            "# React Accessibility & UX Review\n\n## 前端体验检查\n1. 确保交互控件具备清晰语义标签、键盘可达性与焦点反馈。\n2. 核对浅色/深色主题下文本与状态徽章对比度。\n3. 验证窄屏响应式折行、加载态、空状态与错误恢复指引。\n",
            "- [ ] 键盘 Esc/Enter/方向键支持\n- [ ] 双语文案完整同步\n- [ ] 错误与加载态清晰可见\n",
        ),
        "sql-perf" => (
            "PostgreSQL Index & Query Plan",
            "# PostgreSQL Index & Query Plan\n\n## 数据库迁移与索引规范\n1. 所有迁移脚本保证幂等（`IF NOT EXISTS`），严禁运行时隐式迁移。\n2. 高频过滤与排序列均需建立复合索引。\n3. 关注长事务与 Lease 锁竞争。\n",
            "- [ ] 幂等 SQL 迁移\n- [ ] 关键外键与排序索引\n- [ ] EXPLAIN 查询无全表热点\n",
        ),
        "release-notes" => (
            "Semantic Release & Changelog",
            "# Semantic Release & Changelog\n\n## 发布说明规范\n1. 按 Added / Changed / Fixed / Security 归类变更。\n2. 为破坏性 API 变更附带迁移步骤与回滚指南。\n3. 同步维护中英文双语文档。\n",
            "- [ ] 变更分类清晰\n- [ ] 回滚方案明确\n- [ ] 中英文同步\n",
        ),
        _ => (
            slug,
            "# 工程技能规范\n\n请按工程最佳实践执行对应专业审查与自动化验证。\n",
            "- [ ] 确认所有检查项均已通过验证\n",
        ),
    };
    let spec = SkillSpec {
        key: slug.to_string(),
        name: name.to_string(),
        content: content.to_string(),
        files: BTreeMap::from([("references/checklist.md".to_string(), checklist.to_string())]),
    };
    let row = state
        .storage
        .catalog()
        .upsert_skill(req.project_id, &spec, req.project_id.is_none())
        .await?;
    Ok(Json(json!(row)))
}
