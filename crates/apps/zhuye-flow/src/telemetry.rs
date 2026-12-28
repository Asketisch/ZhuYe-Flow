//! 日志与 OTel GenAI Exporter 预留接缝（决策 #3：默认关闭、零外部存储依赖）。

/// OTel GenAI HTTP/OTLP 上报配置（仅通过环境变量读取，未配置时保持纯 stderr 日志）。
#[derive(Debug, Clone)]
pub struct OtelExportConfig {
    pub endpoint: String,
    pub service_name: String,
}

impl OtelExportConfig {
    pub fn from_env() -> Option<Self> {
        let endpoint = std::env::var("ZHUYE_FLOW_OTEL_ENDPOINT")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())?;
        let service_name = std::env::var("ZHUYE_FLOW_OTEL_SERVICE_NAME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "zhuye-flow".to_string());
        Some(Self {
            endpoint,
            service_name,
        })
    }
}

/// 初始化全局 stderr 日志订阅器（避免污染 `sandbox-exec`/`mcp` stdout 协议流），并记录 OTel 预留接缝状态。
pub fn init_telemetry() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
    if let Some(cfg) = OtelExportConfig::from_env() {
        tracing::info!(
            endpoint = %cfg.endpoint,
            service_name = %cfg.service_name,
            "已检测到 OTel GenAI Exporter 配置（接口接缝已预留，当前构建默认仅输出 stderr）"
        );
    }
}
