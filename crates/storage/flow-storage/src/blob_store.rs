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

/// 单次读取产物的最大字节上限（128 MiB），防止超大文件打爆控制面内存。
const MAX_BLOB_READ_BYTES: u64 = 128 * 1024 * 1024;

/// 校验相对路径不含 `..`、根路径、盘符或反斜杠逃逸，并拼接到指定根目录之下。
pub fn safe_join_under_root(root: &Path, relative_path: &str) -> Result<PathBuf, StorageError> {
    if relative_path.is_empty() || relative_path.contains('\0') || relative_path.contains('\\') {
        return Err(StorageError::InvalidInput(format!(
            "非法产物相对路径: {relative_path}"
        )));
    }
    let rel = Path::new(relative_path);
    let mut normalized = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => normalized.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(StorageError::InvalidInput(format!(
                    "非法产物相对路径: {relative_path}"
                )));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(StorageError::InvalidInput(format!(
            "非法产物相对路径: {relative_path}"
        )));
    }
    Ok(root.join(normalized))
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
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|e| StorageError::Backend(format!("创建产物根目录失败: {e}")))?;
        let canon_root = tokio::fs::canonicalize(&self.root)
            .await
            .map_err(|e| StorageError::Backend(format!("解析产物根目录失败: {e}")))?;

        if let Some(parent) = dest.parent() {
            // 逐级检查既有祖先是否存在软链逃逸，避免 `create_dir_all` 穿出根目录。
            let mut cur = self.root.clone();
            if let Ok(rel_parent) = parent.strip_prefix(&self.root) {
                for comp in rel_parent.components() {
                    cur.push(comp);
                    if let Ok(meta) = tokio::fs::symlink_metadata(&cur).await
                        && meta.file_type().is_symlink()
                    {
                        return Err(StorageError::InvalidInput(format!(
                            "产物写入路径禁止符号链接: {relative_path}"
                        )));
                    }
                }
            }
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| StorageError::Backend(format!("创建产物目录失败: {e}")))?;
            let canon_parent = tokio::fs::canonicalize(parent)
                .await
                .map_err(|e| StorageError::Backend(format!("解析产物目录失败: {e}")))?;
            if !canon_parent.starts_with(&canon_root) {
                return Err(StorageError::InvalidInput(format!(
                    "产物写入目录越界逃逸: {relative_path}"
                )));
            }
        }
        if let Ok(meta) = tokio::fs::symlink_metadata(&dest).await
            && meta.file_type().is_symlink()
        {
            return Err(StorageError::InvalidInput(format!(
                "产物目标文件禁止为符号链接: {relative_path}"
            )));
        }

        // 原子写入（同目录临时文件 + rename），避免并发或崩溃产生半截产物。
        let tmp_name = format!(
            ".{}.{}.tmp",
            dest.file_name().and_then(|s| s.to_str()).unwrap_or("blob"),
            Uuid::new_v4().simple()
        );
        let tmp_path = dest
            .parent()
            .map_or_else(|| PathBuf::from(&tmp_name), |p| p.join(&tmp_name));
        tokio::fs::write(&tmp_path, bytes)
            .await
            .map_err(|e| StorageError::Backend(format!("写入临时产物文件失败: {e}")))?;
        if let Err(e) = tokio::fs::rename(&tmp_path, &dest).await {
            let _ = tokio::fs::remove_file(&tmp_path).await;
            return Err(StorageError::Backend(format!("原子落盘产物文件失败: {e}")));
        }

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
        let meta = tokio::fs::metadata(&canon_target)
            .await
            .map_err(|e| StorageError::Backend(format!("读取产物元信息失败: {e}")))?;
        if meta.len() > MAX_BLOB_READ_BYTES {
            return Err(StorageError::InvalidInput(format!(
                "产物文件体积超过上限 ({} > {} 字节): {storage_uri}",
                meta.len(),
                MAX_BLOB_READ_BYTES
            )));
        }
        let bytes = tokio::fs::read(&canon_target)
            .await
            .map_err(|e| StorageError::Backend(format!("读取产物失败: {e}")))?;
        Ok(bytes)
    }

    fn local_root_dir(&self) -> Option<&Path> {
        Some(&self.root)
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
