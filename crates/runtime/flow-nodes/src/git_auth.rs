//! 非交互式 Git 凭据注入辅助（`GIT_ASKPASS` 与临时 `GIT_SSH_COMMAND`）。
//!
//! 密钥仅以 `0700`/`0600` 临时文件存在于节点/Run 隔离目录并在作用域结束后立即清理，
//! 绝不写入 `.git/config` 或嵌入远端 URL。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::sandbox::ActiveSandbox;

/// 持有本次 Git 命令期间临时生成的凭据辅助文件（离开作用域或显式 `cleanup` 后销毁）。
pub struct EphemeralGitAuth {
    pub env_pairs: Vec<(String, String)>,
    host_cleanup_paths: Vec<PathBuf>,
}

/// 对 POSIX sh 路径执行安全单引号转义，防止工作区路径含单引号导致命令注入。
fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

/// 原子创建限定权限文件并写入正文（消除创建与 `chmod` 之间的竞态窗口）。
async fn write_file_with_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;

    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        opts.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = opts.open(path).await?;
    file.write_all(bytes).await?;
    file.flush().await?;
    Ok(())
}

impl EphemeralGitAuth {
    /// 根据工作区上下文环境变量与可选参数准备非交互 Git 鉴权。
    pub async fn prepare(
        workspace_dir: &Path,
        scratch_dir: &Path,
        sandbox: &ActiveSandbox,
        env_map: &BTreeMap<String, String>,
        explicit_token: Option<&str>,
        explicit_ssh_key: Option<&str>,
    ) -> std::io::Result<Self> {
        let mut env_pairs = vec![
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_PAGER".to_string(), "cat".to_string()),
            (
                "GIT_CONFIG_PARAMETERS".to_string(),
                "'credential.helper=' 'core.pager=cat'".to_string(),
            ),
        ];
        let mut host_cleanup_paths = Vec::new();

        let (host_base, runtime_base) = if sandbox.uses_docker() {
            let dir = workspace_dir.join(".zhuye_flow_scratch").join("git_auth");
            (dir, "/workspace/.zhuye_flow_scratch/git_auth".to_string())
        } else {
            let dir = scratch_dir.join("git_auth");
            let s = dir.to_string_lossy().into_owned();
            (dir, s)
        };

        let token = explicit_token
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                env_map
                    .get("ZHUYE_FLOW_GIT_TOKEN")
                    .or_else(|| env_map.get("GIT_TOKEN"))
                    .or_else(|| env_map.get("GITHUB_TOKEN"))
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
            });

        if let Some(tok) = token {
            tokio::fs::create_dir_all(&host_base).await?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let askpass_name = format!("askpass-{id}.sh");
            let token_name = format!("token-{id}");
            let host_script = host_base.join(&askpass_name);
            let host_tok = host_base.join(&token_name);
            let runtime_script = format!("{runtime_base}/{askpass_name}");
            let runtime_tok = format!("{runtime_base}/{token_name}");

            write_file_with_mode(&host_tok, tok.as_bytes(), 0o600).await?;
            let quoted_tok = shell_single_quote(&runtime_tok);
            let script_body = format!(
                "#!/bin/sh\ncase \"$1\" in\n  *Username*|*username*) echo x-access-token ;;\n  *) cat {quoted_tok} ;;\nesac\n"
            );
            write_file_with_mode(&host_script, script_body.as_bytes(), 0o700).await?;

            host_cleanup_paths.push(host_script);
            host_cleanup_paths.push(host_tok);
            env_pairs.push(("GIT_ASKPASS".to_string(), runtime_script));
        }

        let ssh_key = explicit_ssh_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| {
                env_map
                    .get("ZHUYE_FLOW_GIT_SSH_KEY")
                    .or_else(|| env_map.get("GIT_SSH_KEY"))
                    .cloned()
                    .filter(|s| !s.trim().is_empty())
            });

        if let Some(key_body) = ssh_key {
            tokio::fs::create_dir_all(&host_base).await?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let key_name = format!("id-{id}");
            let host_key = host_base.join(&key_name);
            let runtime_key = format!("{runtime_base}/{key_name}");
            let mut normalized = key_body.replace("\r\n", "\n");
            if !normalized.ends_with('\n') {
                normalized.push('\n');
            }
            write_file_with_mode(&host_key, normalized.as_bytes(), 0o600).await?;
            host_cleanup_paths.push(host_key);
            let quoted_key = shell_single_quote(&runtime_key);
            env_pairs.push((
                "GIT_SSH_COMMAND".to_string(),
                format!(
                    "ssh -i {quoted_key} -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new -o BatchMode=yes"
                ),
            ));
        }

        Ok(Self {
            env_pairs,
            host_cleanup_paths,
        })
    }

    /// 显式异步清理临时凭据脚本。
    pub async fn cleanup(&self) {
        for p in &self.host_cleanup_paths {
            let _ = tokio::fs::remove_file(p).await;
        }
    }
}

impl Drop for EphemeralGitAuth {
    fn drop(&mut self) {
        for p in &self.host_cleanup_paths {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flow_protocol::SandboxSpec;

    #[tokio::test]
    async fn ephemeral_auth_writes_and_cleans_askpass_and_ssh_files() {
        let ws = tempfile::tempdir().unwrap();
        let scratch = ws.path().join(".zhuye_flow_scratch");
        let sbx = ActiveSandbox::from_spec(&SandboxSpec::default(), ws.path());
        let env = BTreeMap::from([("GIT_TOKEN".to_string(), "tok-123".to_string())]);

        let paths_copy;
        {
            let auth = EphemeralGitAuth::prepare(
                ws.path(),
                &scratch,
                &sbx,
                &env,
                Some("x-access-token"),
                Some(
                    "-----BEGIN OPENSSH PRIVATE KEY-----\ndemo\n-----END OPENSSH PRIVATE KEY-----",
                ),
            )
            .await
            .unwrap();
            assert!(auth.env_pairs.iter().any(|(k, _)| k == "GIT_ASKPASS"));
            assert!(auth.env_pairs.iter().any(|(k, _)| k == "GIT_SSH_COMMAND"));
            assert_eq!(auth.host_cleanup_paths.len(), 3);
            for p in &auth.host_cleanup_paths {
                assert!(p.exists());
            }
            paths_copy = auth.host_cleanup_paths.clone();
            auth.cleanup().await;
        }
        for p in paths_copy {
            assert!(!p.exists(), "临时 Git 凭据文件应在 cleanup 后删除");
        }
    }
}
