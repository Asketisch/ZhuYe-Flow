//! S3 兼容对象存储 `ArtifactBlobStore` 扩展预留接缝（决策 #3：仅预留接口，默认不接入外部存储服务）。

use async_trait::async_trait;
use uuid::Uuid;

use crate::{ArtifactBlobStore, StorageError};

/// S3 兼容对象存储后端配置（供未来按需挂载 MinIO / R2 / AWS S3）。
#[derive(Debug, Clone)]
pub struct S3CompatibleConfig {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub prefix: String,
}

impl S3CompatibleConfig {
    /// 规范化生成 `s3://<bucket>/<prefix>/<run_id>/<rel_path>` URI。
    pub fn format_uri(&self, run_id: Uuid, relative_path: &str) -> String {
        let pfx = self.prefix.trim_matches('/');
        let rel = relative_path.trim_start_matches('/');
        if pfx.is_empty() {
            format!("s3://{}/{run_id}/{rel}", self.bucket.trim_matches('/'))
        } else {
            format!(
                "s3://{}/{pfx}/{run_id}/{rel}",
                self.bucket.trim_matches('/')
            )
        }
    }
}

/// 预留占位适配器：保持默认部署零外部 DB/存储依赖，调用时显式返回未启用错误。
#[derive(Debug, Clone)]
pub struct ReservedS3BlobStore {
    config: S3CompatibleConfig,
}

impl ReservedS3BlobStore {
    pub fn new(config: S3CompatibleConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &S3CompatibleConfig {
        &self.config
    }
}

#[async_trait]
impl ArtifactBlobStore for ReservedS3BlobStore {
    async fn put_bytes(
        &self,
        _run_id: Uuid,
        _relative_path: &str,
        _bytes: &[u8],
    ) -> Result<(String, String), StorageError> {
        Err(StorageError::InvalidInput(format!(
            "S3 后端接口已预留（bucket={}），当前版本默认仅启用本地 LocalFsBlobStore",
            self.config.bucket
        )))
    }

    async fn read_uri(&self, storage_uri: &str) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::InvalidInput(format!(
            "S3 读取接口已预留（uri={storage_uri}），当前版本默认仅启用本地 LocalFsBlobStore"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_s3_uri_cleanly() {
        let cfg = S3CompatibleConfig {
            endpoint: "http://localhost:9000".into(),
            bucket: "zhuye-artifacts".into(),
            region: "us-east-1".into(),
            prefix: "/prod/".into(),
        };
        let rid = Uuid::nil();
        assert_eq!(
            cfg.format_uri(rid, "/out/report.md"),
            format!("s3://zhuye-artifacts/prod/{rid}/out/report.md")
        );
    }
}
