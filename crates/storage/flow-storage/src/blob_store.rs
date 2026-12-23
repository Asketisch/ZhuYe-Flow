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

    /// 安全解析相对路径（写入前），防止路径穿越与反斜杠分隔绕过。
    fn safe_resolve(&self, run_id: Uuid, relative_path: &str) -> Result<PathBuf, StorageError> {
        let base = self.root.join(run_id.to_string());
        safe_join_under_root(&base, relative_path)
    }
}

/// 校验相对路径不含 `..`、根路径、盘符或反斜杠逃逸，并拼接到指定根目录之下。
pub fn safe_join_under_root(root: &Path, relative_path: &str) -> Result<PathBuf, StorageError> {
    if relative_path.is_empty() || relative_path.contains('\0') || relative_path.contains('\\') {
        return Err(StorageError::InvalidInput(format!(
            "非法产物相对路径: {relative_path}"
        )));
    }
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
    Ok(root.join(rel))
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

    /// 从存储 URI 读取产物字节（契约 scheme：`local://`，复用路径校验与 canonicalize 包含断言）。
    async fn read_uri(&self, storage_uri: &str) -> Result<Vec<u8>, StorageError> {
        let rel = storage_uri.strip_prefix("local://").ok_or_else(|| {
            StorageError::InvalidInput(format!("不支持的存储 URI: {storage_uri}"))
        })?;
        let candidate = safe_join_under_root(&self.root, rel)?;
        let canon_root = tokio::fs::canonicalize(&self.root)
            .await
            .map_err(|e| StorageError::Backend(format!("解析产物根目录失败: {e}")))?;
        let canon_target = tokio::fs::canonicalize(&candidate)
            .await
            .map_err(|e| StorageError::Backend(format!("读取产物失败: {e}")))?;
        if !canon_target.starts_with(&canon_root) {
            return Err(StorageError::InvalidInput(format!(
                "产物路径越界逃逸: {storage_uri}"
            )));
        }
        let bytes = tokio::fs::read(&canon_target)
            .await
            .map_err(|e| StorageError::Backend(format!("读取产物失败: {e}")))?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_uri_blocks_traversal_and_symlink_escape() {
        let base = std::env::temp_dir().join(format!("zf-blob-test-{}", Uuid::new_v4().simple()));
        let root = base.join("root");
        let outside = base.join("outside");
        tokio::fs::create_dir_all(&root).await.unwrap();
        tokio::fs::create_dir_all(&outside).await.unwrap();
        let secret = outside.join("secret.txt");
        tokio::fs::write(&secret, b"top-secret").await.unwrap();

        let store = LocalFsBlobStore::new(&root);
        assert!(store.read_uri("local://../secret.txt").await.is_err());
        assert!(store.read_uri("local:///etc/passwd").await.is_err());
        assert!(store.read_uri("local://foo\\..\\bar").await.is_err());

        #[cfg(unix)]
        {
            let link = root.join("escape.txt");
            std::os::unix::fs::symlink(&secret, &link).unwrap();
            assert!(store.read_uri("local://escape.txt").await.is_err());
        }
        let _ = tokio::fs::remove_dir_all(&base).await;
    }
}
