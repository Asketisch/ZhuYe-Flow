#![deny(warnings)]
//! `ZhuYe-Flow` 统一入口命令行。

pub mod mcp_stdio;
pub mod runner_daemon;
pub mod sandbox_exec;
pub mod seed;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use flow_api::ApiConfig;
use flow_domain::{parse_toml_document, resolve_and_validate_toml};
use flow_engine::{EngineConfig, WorkflowEngine};
use flow_harness::HarnessRegistry;
use flow_nodes::NodeRegistry;
use flow_protocol::WorkflowSnapshot;
use flow_storage::{PgStorage, StorageConfig};
use flow_worker::WorkerConfig;
use serde_json::json;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Parser)]
#[command(
    name = "zhuye-flow",
    about = "ZhuYe-Flow 团队级 Task 与 Agent 协作工作流平台"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// 启动控制面 REST + SSE 服务
    Api {
        #[arg(long, alias = "bind")]
        listen: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long)]
        static_dir: Option<PathBuf>,
        #[arg(long)]
        jwt_secret: Option<String>,
        #[arg(long)]
        master_key: Option<String>,
    },
    /// 启动无状态执行面 Worker 守护进程
    Worker {
        #[arg(long)]
        worker_id: Option<String>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long)]
        workspace_dir: Option<PathBuf>,
        #[arg(long)]
        master_key: Option<String>,
        #[arg(long, alias = "concurrency", default_value_t = 4)]
        max_concurrent_runs: usize,
        #[arg(long, default_value_t = 30)]
        lease_secs: i64,
    },
    /// 单进程一体化启动控制面 + 执行面（本地开发或轻量团队部署）
    All {
        #[arg(long, alias = "bind")]
        listen: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long)]
        workspace_dir: Option<PathBuf>,
        #[arg(long)]
        static_dir: Option<PathBuf>,
        #[arg(long)]
        jwt_secret: Option<String>,
        #[arg(long)]
        master_key: Option<String>,
        #[arg(long, alias = "concurrency", default_value_t = 4)]
        max_concurrent_runs: usize,
    },
    /// 显式执行 PostgreSQL Schema 迁移
    Migrate {
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
    },
    /// 显式加载并导入内置 Agent 角色与通用 SOP 蓝图
    SeedBlueprints {
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long, default_value = "./templates")]
        templates_dir: PathBuf,
    },
    /// 校验工作流 TOML 定义（支持 extends 继承链与图拓扑校验）
    Validate {
        file: PathBuf,
        #[arg(long)]
        templates_dir: Option<PathBuf>,
    },
    /// 一次性本地执行指定工作流 TOML（需 PG 存储就绪）
    Exec {
        file: PathBuf,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long)]
        workspace_dir: Option<PathBuf>,
    },
    /// 启动本地 stdio MCP 代理桥接控制面 `/mcp` 网关
    Mcp {
        #[arg(long, default_value = "http://127.0.0.1:8090")]
        url: String,
        #[arg(long)]
        token: Option<String>,
    },
    /// 注册并运行远程执行机 Runner 守护进程
    Runner {
        #[arg(long, default_value = "http://127.0.0.1:8090")]
        url: String,
        #[arg(long)]
        bind_code: Option<String>,
        #[arg(long)]
        token: Option<String>,
        #[arg(long, default_value = "local-runner")]
        name: String,
        #[arg(long)]
        once: bool,
    },
    /// 容器内无 DB 沙箱执行入口（`agent` / `http`，经 stdin/stdout JSONL 通信）
    SandboxExec {
        /// 执行模式：`agent` 或 `http`
        mode: String,
    },
}

fn env_str(cli_val: Option<String>, key: &str, default: &str) -> String {
    cli_val
        .or_else(|| std::env::var(key).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| default.to_string())
}

fn env_path_any(cli_val: Option<PathBuf>, keys: &[&str], default: &str) -> PathBuf {
    cli_val
        .or_else(|| {
            keys.iter()
                .find_map(|k| std::env::var(k).ok().filter(|s| !s.is_empty()))
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(default))
}

fn resolve_artifacts_dir(cli_val: Option<PathBuf>) -> PathBuf {
    env_path_any(
        cli_val,
        &["ZHUYE_FLOW_ARTIFACT_DIR", "ZHUYE_FLOW_ARTIFACTS_DIR"],
        "./data/artifacts",
    )
}

fn resolve_workspace_dir(cli_val: Option<PathBuf>) -> PathBuf {
    env_path_any(
        cli_val,
        &["ZHUYE_FLOW_WORKSPACE_ROOT", "ZHUYE_FLOW_WORKSPACE_DIR"],
        "./data/workspaces",
    )
}

fn resolve_db_url(cli_val: Option<String>) -> String {
    env_str(
        cli_val,
        "DATABASE_URL",
        "postgres://zhuye_flow:zhuye_flow_dev@localhost:5432/zhuye_flow",
    )
}

fn resolve_listen_addr(cli_val: Option<SocketAddr>) -> SocketAddr {
    if let Some(addr) = cli_val {
        return addr;
    }
    if let Ok(raw) = std::env::var("ZHUYE_FLOW_LISTEN")
        && let Ok(addr) = raw.parse()
    {
        return addr;
    }
    let port: u16 = std::env::var("ZHUYE_FLOW_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8090);
    SocketAddr::from(([0, 0, 0, 0], port))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Api {
            listen,
            database_url,
            artifacts_dir,
            static_dir,
            jwt_secret,
            master_key,
        } => {
            flow_api::serve(ApiConfig {
                listen_addr: resolve_listen_addr(listen),
                database_url: resolve_db_url(database_url),
                artifact_root_dir: resolve_artifacts_dir(artifacts_dir),
                static_dir: static_dir.or_else(|| {
                    std::env::var("ZHUYE_FLOW_STATIC_DIR")
                        .ok()
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                }),
                jwt_secret: env_str(
                    jwt_secret,
                    "ZHUYE_FLOW_JWT_SECRET",
                    "zhuye-flow-dev-jwt-secret-change-me",
                ),
                master_key: env_str(
                    master_key,
                    "ZHUYE_FLOW_MASTER_KEY",
                    "zhuye-flow-dev-master-key-change-me",
                ),
            })
            .await?;
        }
        Commands::Worker {
            worker_id,
            database_url,
            artifacts_dir,
            workspace_dir,
            master_key,
            max_concurrent_runs,
            lease_secs,
        } => {
            flow_worker::run_worker(WorkerConfig {
                worker_id: env_str(
                    worker_id,
                    "ZHUYE_FLOW_WORKER_ID",
                    &format!("worker-{}", std::process::id()),
                ),
                database_url: resolve_db_url(database_url),
                artifact_root_dir: resolve_artifacts_dir(artifacts_dir),
                workspace_base: resolve_workspace_dir(workspace_dir),
                master_key: env_str(
                    master_key,
                    "ZHUYE_FLOW_MASTER_KEY",
                    "zhuye-flow-dev-master-key-change-me",
                ),
                max_concurrent_runs,
                lease_secs,
            })
            .await?;
        }
        Commands::All {
            listen,
            database_url,
            artifacts_dir,
            workspace_dir,
            static_dir,
            jwt_secret,
            master_key,
            max_concurrent_runs,
        } => {
            let db_url = resolve_db_url(database_url);
            let art_dir = resolve_artifacts_dir(artifacts_dir);
            let mkey = env_str(
                master_key,
                "ZHUYE_FLOW_MASTER_KEY",
                "zhuye-flow-dev-master-key-change-me",
            );
            let api_cfg = ApiConfig {
                listen_addr: resolve_listen_addr(listen),
                database_url: db_url.clone(),
                artifact_root_dir: art_dir.clone(),
                static_dir: static_dir.or_else(|| {
                    std::env::var("ZHUYE_FLOW_STATIC_DIR")
                        .ok()
                        .filter(|s| !s.is_empty())
                        .map(PathBuf::from)
                }),
                jwt_secret: env_str(
                    jwt_secret,
                    "ZHUYE_FLOW_JWT_SECRET",
                    "zhuye-flow-dev-jwt-secret-change-me",
                ),
                master_key: mkey.clone(),
            };
            let worker_cfg = WorkerConfig {
                worker_id: format!("all-worker-{}", std::process::id()),
                database_url: db_url,
                artifact_root_dir: art_dir,
                workspace_base: resolve_workspace_dir(workspace_dir),
                master_key: mkey,
                max_concurrent_runs,
                lease_secs: 30,
            };
            let (a, w) = tokio::join!(
                flow_api::serve(api_cfg),
                flow_worker::run_worker(worker_cfg)
            );
            a?;
            w?;
        }
        Commands::Migrate {
            database_url,
            artifacts_dir,
        } => {
            let storage = PgStorage::connect(&StorageConfig {
                database_url: resolve_db_url(database_url),
                artifact_root_dir: resolve_artifacts_dir(artifacts_dir),
            })
            .await?;
            storage.migrate().await?;
            println!("数据库迁移执行完成。");
        }
        Commands::SeedBlueprints {
            database_url,
            artifacts_dir,
            templates_dir,
        } => {
            let storage = PgStorage::connect(&StorageConfig {
                database_url: resolve_db_url(database_url),
                artifact_root_dir: resolve_artifacts_dir(artifacts_dir),
            })
            .await?;
            let (roles, sops) = seed::seed_templates_dir(&storage, &templates_dir).await?;
            println!("已同步 {roles} 个角色定义、{sops} 套 SOP 蓝图。");
        }
        Commands::Validate {
            file,
            templates_dir,
        } => {
            let src = std::fs::read_to_string(&file)?;
            let parent_dir = templates_dir.map_or_else(
                || {
                    file.parent()
                        .unwrap_or(PathBuf::new().as_path())
                        .to_path_buf()
                },
                |d| d.join("sops"),
            );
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
            println!(
                "工作流 `{}`（{}）校验通过：{} 个主节点，{} 个收尾节点。",
                ir.key,
                ir.name,
                ir.nodes.len(),
                ir.finally_nodes.len()
            );
        }
        Commands::Exec {
            file,
            database_url,
            artifacts_dir,
            workspace_dir,
        } => {
            let src = std::fs::read_to_string(&file)?;
            let parent_dir = file
                .parent()
                .unwrap_or(PathBuf::new().as_path())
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
                database_url: resolve_db_url(database_url),
                artifact_root_dir: resolve_artifacts_dir(artifacts_dir),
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
                    workspace_base: resolve_workspace_dir(workspace_dir),
                    vault: None,
                    max_parallel_nodes: 4,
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
        }
        Commands::Mcp { url, token } => {
            let resolved_url = std::env::var("ZHUYE_FLOW_URL").unwrap_or(url);
            let resolved_tok = token
                .or_else(|| std::env::var("ZHUYE_FLOW_TOKEN").ok())
                .unwrap_or_default();
            mcp_stdio::run_mcp_stdio_bridge(resolved_url, resolved_tok).await?;
        }
        Commands::Runner {
            url,
            bind_code,
            token,
            name,
            once,
        } => {
            let resolved_url = std::env::var("ZHUYE_FLOW_URL").unwrap_or(url);
            runner_daemon::run_runner_daemon(resolved_url, bind_code, token, name, once).await?;
        }
        Commands::SandboxExec { mode } => {
            sandbox_exec::run_sandbox_exec(&mode).await?;
        }
    }
    Ok(())
}
