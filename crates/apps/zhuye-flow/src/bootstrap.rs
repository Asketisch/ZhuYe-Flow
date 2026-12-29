//! 密钥 fail-closed 解析与首个平台管理员显式引导子命令（`bootstrap-admin`）。

use flow_domain::{is_weak_or_placeholder_secret, validate_password_strength};
use flow_storage::{PgStorage, StorageConfig};

/// 检查是否显式启用了开发模式（允许本地默认密钥）。
pub fn is_dev_mode(cli_dev: bool) -> bool {
    cli_dev
        || matches!(
            std::env::var("ZHUYE_FLOW_DEV_MODE").as_deref(),
            Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes") | Ok("YES")
        )
}

/// 解析关键安全密钥；非开发模式下拒绝缺失、过短或默认/占位密钥（fail-closed）。
pub fn resolve_secret(
    cli_val: Option<String>,
    env_key: &str,
    dev_default: &str,
    dev_mode: bool,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let val = cli_val
        .or_else(|| std::env::var(env_key).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    match val {
        Some(secret) => {
            if !dev_mode && is_weak_or_placeholder_secret(&secret) {
                return Err(format!(
                    "拒绝使用弱密钥或默认占位值启动：{env_key}。请配置至少 16 字节强随机密钥，或仅在本地开发测试时显式传 --dev / ZHUYE_FLOW_DEV_MODE=true。"
                )
                .into());
            }
            Ok(secret)
        }
        None if dev_mode => {
            eprintln!("[warn] 当前处于开发模式，{env_key} 使用内置开发默认值，严禁用于生产环境。");
            Ok(dev_default.to_string())
        }
        None => Err(format!(
            "缺少必需密钥环境变量 {env_key}。请配置强随机密钥，或仅在本地开发测试时显式传 --dev / ZHUYE_FLOW_DEV_MODE=true。"
        )
        .into()),
    }
}

/// 显式创建或引导平台管理员账号（替代竞态的“首个注册者自动成管理员”生产路径）。
pub async fn run_bootstrap_admin(
    database_url: String,
    artifacts_dir: std::path::PathBuf,
    email: String,
    display_name: String,
    password: String,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let email = email.trim().to_string();
    if email.is_empty() {
        return Err("管理员邮箱不能为空".into());
    }
    validate_password_strength(&password)
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;

    let storage = PgStorage::connect(&StorageConfig {
        database_url,
        artifact_root_dir: artifacts_dir,
    })
    .await?;
    let pw_hash = flow_api::auth::hash_password_for_cli(&password)?;
    let user = storage
        .users()
        .create_user(&email, display_name.trim(), &pw_hash, "platform_admin")
        .await?;
    println!("已创建平台管理员账号：id={}, email={}", user.id, user.email);
    Ok(())
}

/// 本地一次性执行指定工作流 TOML（需 PostgreSQL 就绪）。
pub async fn run_exec_command(
    file: std::path::PathBuf,
    database_url: String,
    artifacts_dir: std::path::PathBuf,
    workspace_dir: std::path::PathBuf,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use std::sync::Arc;

    use flow_domain::{parse_toml_document, resolve_and_validate_toml};
    use flow_engine::{EngineConfig, WorkflowEngine};
    use flow_harness::HarnessRegistry;
    use flow_nodes::NodeRegistry;
    use flow_protocol::WorkflowSnapshot;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    let src = std::fs::read_to_string(&file)?;
    let parent_dir = file
        .parent()
        .unwrap_or(std::path::Path::new(""))
        .to_path_buf();
    let ir = resolve_and_validate_toml(&src, &mut |parent_key| {
        let candidate = parent_dir.join(format!("{parent_key}.toml"));
        if !candidate.exists() {
            return Ok(None);
        }
        let p_src = std::fs::read_to_string(&candidate).map_err(|e| e.to_string())?;
        parse_toml_document(&p_src)
            .map(Some)
            .map_err(|e| e.to_string())
    })?;
    let storage = PgStorage::connect(&StorageConfig {
        database_url,
        artifact_root_dir: artifacts_dir,
    })
    .await?;
    let wf = storage
        .workflows()
        .upsert_workflow(None, false, ir.extends.as_deref(), &src, &ir, None, true)
        .await?;
    let snap = WorkflowSnapshot {
        workflow: ir,
        roles: Default::default(),
        skills: Default::default(),
        mcp_servers: Default::default(),
        rules: Default::default(),
        toolhub_tools: Default::default(),
        runtime_profiles: Default::default(),
        sandbox_profiles: Default::default(),
        frozen_at: chrono::Utc::now(),
    };
    let run = storage
        .runs()
        .create_run(
            None,
            wf.id,
            wf.current_revision,
            None,
            None,
            json!(snap),
            json!({}),
            json!({}),
        )
        .await?;
    let claimed = storage
        .runs()
        .claim_specific_run(run.id, "cli-exec", 60)
        .await?
        .unwrap_or(run);
    let engine = WorkflowEngine::new(
        storage,
        EngineConfig {
            worker_id: "cli-exec".to_string(),
            workspace_base: workspace_dir,
            vault: None,
            max_parallel_nodes: std::env::var("ZHUYE_FLOW_MAX_PARALLEL_NODES")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .map_or(4, |n| n.clamp(1, 64)),
            harnesses: Arc::new(HarnessRegistry::with_defaults()),
            nodes: Arc::new(NodeRegistry::with_defaults()),
        },
    );
    let out = engine
        .execute_run(&claimed, CancellationToken::new())
        .await?;
    println!(
        "Run `{}` 执行结束：status={} error={:?}",
        claimed.id,
        out.status.as_str(),
        out.error
    );
    if out.status != flow_protocol::RunStatus::Succeeded {
        return Err(format!(
            "工作流执行未成功：status={} error={:?}",
            out.status.as_str(),
            out.error
        )
        .into());
    }
    Ok(())
}

/// 按「显式 `--url` 参数 > `ZHUYE_FLOW_URL` 环境变量 > 默认本地端口」顺序解析控制面地址。
pub fn resolve_server_url(url: Option<String>) -> String {
    url.or_else(|| std::env::var("ZHUYE_FLOW_URL").ok())
        .unwrap_or_else(|| "http://127.0.0.1:8090".to_string())
}
