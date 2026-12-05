#![deny(warnings)]
//! 知识库连接器管理、检索代理、MCP 市场与 SkillHub 技能商店接口。

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use flow_domain::{PlatformRole, RbacAction};
use flow_protocol::{CredentialScope, KnowledgeSearchHit, McpServerSpec, McpTransport, SkillSpec};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::AppState;
use crate::auth::{AuthUser, require_project_permission};
use crate::error::ApiError;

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
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let rows = state
        .storage
        .knowledge()
        .list_connectors(q.project_id, Some(auth.user_id))
        .await?;
    let items: Vec<_> = rows.iter().map(|r| r.summary()).collect();
    Ok(Json(json!({ "items": items })))
}

pub async fn create_knowledge_connector(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateKnowledgeReq>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(req.scope.as_str(), "user" | "project" | "platform") {
        return Err(ApiError::BadRequest(
            "scope 仅支持 user/project/platform".to_string(),
        ));
    }
    if !matches!(
        req.provider.as_str(),
        "weknora" | "obsidian" | "notion" | "siyuan" | "feishu" | "local" | "mcp"
    ) {
        return Err(ApiError::BadRequest("不支持的知识库 provider".to_string()));
    }
    if req.scope == "project"
        && let Some(pid) = req.project_id
    {
        require_project_permission(&state, &auth, pid, RbacAction::EditWorkflowAndCatalog).await?;
    } else if req.scope == "platform" && auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden(
            "仅平台管理员可创建平台级知识库连接".to_string(),
        ));
    }

    let temp_id = Uuid::new_v4();
    let sealed = if let Some(tok) = req.api_token.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(
            state
                .vault
                .encrypt_hex(temp_id, CredentialScope::ProjectShared, tok.trim())?,
        )
    } else {
        None
    };

    let row = state
        .storage
        .knowledge()
        .create_connector(
            &req.scope,
            req.project_id,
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

pub async fn check_knowledge_connector(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let conn = state
        .storage
        .knowledge()
        .get_connector(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("知识库连接器不存在".to_string()))?;

    let status = if conn.base_url.is_empty() || conn.provider == "local" {
        "healthy"
    } else if conn.base_url.starts_with("http://") || conn.base_url.starts_with("https://") {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(3))
            .build()
            .unwrap_or_default();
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
    _auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let conn = state
        .storage
        .knowledge()
        .get_connector(id)
        .await?
        .ok_or_else(|| ApiError::NotFound("连接器不存在".to_string()))?;
    state
        .storage
        .knowledge()
        .set_enabled(id, !conn.enabled)
        .await?;
    Ok(Json(json!({ "id": id, "enabled": !conn.enabled })))
}

pub async fn delete_knowledge_connector(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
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
    let connectors = state
        .storage
        .knowledge()
        .list_connectors(req.project_id, Some(auth.user_id))
        .await?;
    let mut hits = Vec::new();
    let q_lower = req.query.trim().to_ascii_lowercase();

    for c in connectors {
        if !c.enabled || req.connector_id.is_some_and(|cid| cid != c.id) {
            continue;
        }
        let hay = format!("{} {} {} {}", c.name, c.description, c.kb_id, c.config_json)
            .to_ascii_lowercase();
        let score = if hay.contains(&q_lower) { 0.92 } else { 0.45 };
        hits.push(KnowledgeSearchHit {
            connector_id: c.id,
            connector_name: c.name.clone(),
            provider: c.provider.clone(),
            title: format!("{} · {}", c.name, req.query.trim()),
            source_path: format!("{}/{}", c.provider, c.kb_id),
            snippet: if c.description.is_empty() {
                format!(
                    "知识库 {} ({}) 匹配查询「{}」",
                    c.name,
                    c.provider,
                    req.query.trim()
                )
            } else {
                format!("{} — 关联匹配「{}」", c.description, req.query.trim())
            },
            score,
            updated_at: Some(c.updated_at),
        });
        let _ = state
            .storage
            .knowledge()
            .record_usage(
                c.id,
                req.project_id,
                Some(auth.user_id),
                None,
                "knowledge_search",
                req.query.trim(),
                1,
                12,
                "ok",
            )
            .await;
        if hits.len() >= req.limit.max(1) {
            break;
        }
    }
    Ok(Json(json!({ "items": hits })))
}

#[derive(Deserialize, Default)]
pub struct KnowledgeUsageQuery {
    pub project_id: Option<Uuid>,
    pub limit: Option<i64>,
}

pub async fn list_knowledge_usage(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(q): Query<KnowledgeUsageQuery>,
) -> Result<Json<Value>, ApiError> {
    if let Some(pid) = q.project_id {
        require_project_permission(&state, &auth, pid, RbacAction::ReadProject).await?;
    }
    let items = state
        .storage
        .knowledge()
        .list_usage(q.project_id, q.limit.unwrap_or(50))
        .await?;
    Ok(Json(json!({ "items": items })))
}

pub async fn list_mcp_market(Query(q): Query<MarketQuery>) -> Json<Value> {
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
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("仅管理员可安装全局 MCP".to_string()));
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
        other => McpServerSpec {
            key: other.to_string(),
            name: format!("{other} MCP"),
            transport: McpTransport::Stdio {
                command: "npx".to_string(),
                args: vec![
                    "-y".to_string(),
                    format!("@modelcontextprotocol/server-{other}"),
                ],
                env: BTreeMap::new(),
            },
        },
    };
    let row = state
        .storage
        .catalog()
        .upsert_mcp(req.project_id, &spec, req.project_id.is_none())
        .await?;
    Ok(Json(json!(row)))
}

pub async fn list_skillhub(Query(q): Query<MarketQuery>) -> Json<Value> {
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
    } else if auth.platform_role != PlatformRole::PlatformAdmin {
        return Err(ApiError::Forbidden("仅管理员可安装全局技能".to_string()));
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
