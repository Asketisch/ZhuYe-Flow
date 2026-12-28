//! `zhuye-flow` CLI 参数与子命令定义（从 `main.rs` 拆分以维持单文件 ≤ 500 行预算）。

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "zhuye-flow",
    about = "ZhuYe-Flow 团队级 Task 与 Agent 协作工作流平台"
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Commands {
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
        #[arg(long, default_value_t = false)]
        dev: bool,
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
        #[arg(long, default_value_t = false)]
        dev: bool,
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
        #[arg(long, default_value_t = false)]
        dev: bool,
    },
    /// 显式执行 PostgreSQL Schema 迁移
    Migrate {
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
    },
    /// 显式创建平台管理员账号（替代默认开放注册的首用户竞态）
    BootstrapAdmin {
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        artifacts_dir: Option<PathBuf>,
        #[arg(long)]
        email: String,
        #[arg(long, default_value = "Platform Admin")]
        display_name: String,
        #[arg(long)]
        password: String,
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
