//! 外部 Agent CLI 兼容性探测、版本黑名单拦截与技能物化哈希诊断。
//!
//! - 启动前校验 CLI `--version` 是否命中 `provider-cli-blocklist.json`；
//! - 清洗会干扰子 CLI 行为的嵌套会话环境变量（如 `CLAUDECODE`、`CLAUDE_CODE_ENTRYPOINT`）；
//! - 单个进程异常退出时只回收自身作用域，不影响同 Worker 其他并发节点。

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::process::Command;

use crate::HarnessError;

/// 必须从外部 CLI 子进程环境中清除的嵌套宿主变量。
pub const NESTED_HOST_ENV_VARS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CONFIG_DIR",
    "CODEX_INTERNAL_ORIGIN",
];

/// 版本黑名单文件结构。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CliBlocklist {
    #[serde(default)]
    pub blocked: BTreeMap<String, Vec<String>>,
}

/// 技能目录兼容性与规范诊断项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCompatIssue {
    pub skill_key: String,
    pub message: String,
}

/// 解析 `--version` 文本中首个语义版本号（如 `codex 0.174.0 (abc)` -> `0.174.0`）。
pub fn extract_semver_token(raw: &str) -> Option<String> {
    for part in raw.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '[' | ']')) {
        let trimmed = part.trim_start_matches('v');
        let segs: Vec<&str> = trimmed.split('.').collect();
        if segs.len() >= 2
            && segs[0].chars().all(|c| c.is_ascii_digit())
            && !segs[0].is_empty()
            && segs[1].chars().take_while(char::is_ascii_digit).count() > 0
        {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// 判断给定版本号是否命中黑名单规则（支持精确匹配或前缀匹配）。
pub fn is_version_blocked(
    blocklist: &CliBlocklist,
    provider_id: &str,
    version_output: &str,
) -> Option<String> {
    let rules = blocklist.blocked.get(provider_id)?;
    if rules.is_empty() {
        return None;
    }
    let detected = extract_semver_token(version_output)?;
    for rule in rules {
        let r = rule.trim().trim_start_matches('v');
        if !r.is_empty() && (detected == r || detected.starts_with(&format!("{r}."))) {
            return Some(detected);
        }
    }
    None
}

/// 从默认路径或 `ZHUYE_FLOW_CLI_BLOCKLIST_PATH` 读取版本黑名单（缺失或损坏时安全回退为空表）。
pub fn load_cli_blocklist() -> CliBlocklist {
    let path = std::env::var("ZHUYE_FLOW_CLI_BLOCKLIST_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "provider-cli-blocklist.json".to_string());
    let Ok(text) = std::fs::read_to_string(path) else {
        return CliBlocklist::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 探测目标 CLI `--version` 并拦截命中黑名单的已知故障版本（可通过环境变量应急放行）。
pub async fn ensure_cli_not_blocked(provider_id: &str, bin: &str) -> Result<(), HarnessError> {
    let allow_blocked = std::env::var("ZHUYE_FLOW_ALLOW_BLOCKED_CLI")
        .is_ok_and(|v| v.trim() == "1" || v.eq_ignore_ascii_case("true"));
    if allow_blocked {
        return Ok(());
    }
    let blocklist = load_cli_blocklist();
    if blocklist.blocked.get(provider_id).is_none_or(Vec::is_empty) {
        return Ok(());
    }
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in NESTED_HOST_ENV_VARS {
        cmd.env_remove(key);
    }
    let Ok(out) = tokio::time::timeout(std::time::Duration::from_secs(5), cmd.output()).await
    else {
        return Ok(());
    };
    let Ok(out) = out else {
        return Ok(());
    };
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if let Some(ver) = is_version_blocked(&blocklist, provider_id, &combined) {
        return Err(HarnessError::Init(format!(
            "外部 CLI `{provider_id}` 版本 {ver} 命中故障黑名单，已阻止启动；请升级/回退 CLI 或临时设置 ZHUYE_FLOW_ALLOW_BLOCKED_CLI=1"
        )));
    }
    Ok(())
}

/// 为物化后的技能目录计算 SHA-256 文件锁摘要，并检测缺失 `SKILL.md` 等兼容问题。
pub fn compute_skill_dir_lock(
    skill_root: &Path,
) -> (BTreeMap<String, String>, Vec<SkillCompatIssue>) {
    let mut hashes = BTreeMap::new();
    let mut issues = Vec::new();
    let Ok(entries) = std::fs::read_dir(skill_root) else {
        return (hashes, issues);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let key = entry.file_name().to_string_lossy().into_owned();
        let skill_md = path.join("SKILL.md");
        match std::fs::read(&skill_md) {
            Ok(bytes) => {
                let digest = Sha256::digest(&bytes);
                let mut hex = String::with_capacity(digest.len() * 2);
                for b in digest {
                    use std::fmt::Write as _;
                    let _ = write!(&mut hex, "{b:02x}");
                }
                hashes.insert(key, hex);
            }
            Err(_) => {
                issues.push(SkillCompatIssue {
                    skill_key: key,
                    message: "技能目录缺少 SKILL.md，目标 CLI 将忽略该技能".to_string(),
                });
            }
        }
    }
    (hashes, issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_semver_and_matches_blocklist() {
        assert_eq!(
            extract_semver_token("codex-cli v0.174.2 (linux)").as_deref(),
            Some("0.174.2")
        );
        let mut bl = CliBlocklist::default();
        bl.blocked
            .insert("codex".into(), vec!["0.174.2".into(), "0.173".into()]);
        assert_eq!(
            is_version_blocked(&bl, "codex", "codex 0.174.2").as_deref(),
            Some("0.174.2")
        );
        assert_eq!(
            is_version_blocked(&bl, "codex", "codex 0.173.9").as_deref(),
            Some("0.173.9")
        );
        assert!(is_version_blocked(&bl, "codex", "codex 0.175.0").is_none());
        assert!(is_version_blocked(&bl, "claude-code", "0.174.2").is_none());
    }
}
