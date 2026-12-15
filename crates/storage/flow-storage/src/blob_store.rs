//! 本地共享卷产物存储实现（首期默认后端）。

use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{ArtifactBlobStore, StorageError};

/// 基于共享文件系统目录的产物存储实现。
#[derive(Debug, Clone)]
pub struct LocalFsBlobStore {
    root: PathBuf,
}

impl LocalFsBlobStore {
    /// 指定产物根目录构造存储实例。
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// 安全解析相对路径，防止路径穿越攻击。
    fn safe_resolve(&self, run_id: Uuid, relative_path: &str) -> Result<PathBuf, StorageError> {
        let rel = Path::new(relative_path);
        for comp in rel.components() {
            match comp {
                Component::Normal(_) | Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(StorageError::InvalidInput(format!(
                        "非法产物相对路径: {relative_path}"
                    )));
                }
            }
        }
        Ok(self.root.join(run_id.to_string()).join(rel))
    }
}

#[async_trait]
impl ArtifactBlobStore for LocalFsBlobStore {
    async fn put_bytes(
        &self,
        run_id: Uuid,
        relative_path: &str,
        bytes: &[u8],
    ) -> Result<(String, String), StorageError> {
        let dest = self.safe_resolve(run_id, relative_path)?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| StorageError::Backend(format!("创建产物目录失败: {e}")))?;
        }
        tokio::fs::write(&dest, bytes)
            .await
            .map_err(|e| StorageError::Backend(format!("写入产物文件失败: {e}")))?;

        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let clean_rel = relative_path.trim_start_matches("./");
        Ok((format!("local://{run_id}/{clean_rel}"), digest))
    }

    /// 从存储 URI 读取产物字节（契约 scheme：`local://`，相对根目录解析）。
    async fn read_uri(&self, storage_uri: &str) -> Result<Vec<u8>, StorageError> {
        let rel = storage_uri.strip_prefix("local://").ok_or_else(|| {
            StorageError::InvalidInput(format!("不支持的存储 URI: {storage_uri}"))
        })?;
        let full = self.root.join(rel);
        let bytes = tokio::fs::read(&full)
            .await
            .map_err(|e| StorageError::Backend(format!("读取产物失败: {e}")))?;
        Ok(bytes)
    }
}
