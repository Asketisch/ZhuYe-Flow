//! UTF-8 边界安全的脱敏输出预算截断器。
//!
//! 明确区分“源记录因预算被永久截断（`truncated = true`）”与前端界面折叠显示：
//! 始终先执行敏感信息脱敏与 NUL 清理，再在完整 UTF-8 字符边界截断至字节上限。

use crate::sanitize::redact_secrets;

/// 工具输出预览默认字节上限（8 KiB）。
pub const DEFAULT_TOOL_PREVIEW_BYTES: usize = 8 * 1024;

/// 命令标准输出/错误事件预览字节上限（16 KiB）。
pub const DEFAULT_COMMAND_PREVIEW_BYTES: usize = 16 * 1024;

/// 对文本先清理 NUL 与脱敏，再按 UTF-8 完整字符边界截断至 `max_bytes`。
///
/// 返回 `(预览文本, 是否因超出预算而发生截断)`。
pub fn truncate_preview_utf8(raw: &str, max_bytes: usize) -> (String, bool) {
    let cleaned = if raw.contains('\0') {
        raw.replace('\0', "")
    } else {
        raw.to_string()
    };
    let sanitized = redact_secrets(&cleaned);
    if sanitized.len() <= max_bytes {
        return (sanitized, false);
    }
    let mut end = max_bytes;
    while end > 0 && !sanitized.is_char_boundary(end) {
        end -= 1;
    }
    (sanitized[..end].to_string(), true)
}

/// 将长输出按首尾保留策略脱敏截断（便于异常堆栈既看头部上下文又看末尾报错）。
pub fn truncate_head_tail_utf8(raw: &str, max_bytes: usize) -> (String, bool) {
    let cleaned = if raw.contains('\0') {
        raw.replace('\0', "")
    } else {
        raw.to_string()
    };
    let sanitized = redact_secrets(&cleaned);
    if sanitized.len() <= max_bytes {
        return (sanitized, false);
    }
    let marker = "\n... [输出已按预算截断] ...\n";
    if max_bytes <= marker.len() + 16 {
        return truncate_preview_utf8(&sanitized, max_bytes);
    }
    let remain = max_bytes - marker.len();
    let head_budget = remain / 2;
    let tail_budget = remain - head_budget;

    let mut head_end = head_budget;
    while head_end > 0 && !sanitized.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = sanitized.len().saturating_sub(tail_budget);
    while tail_start < sanitized.len() && !sanitized.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    (
        format!(
            "{}{marker}{}",
            &sanitized[..head_end],
            &sanitized[tail_start..]
        ),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_utf8_boundaries_and_flags_truncation() {
        let text = "中文测试内容😀".repeat(20);
        let (preview, truncated) = truncate_preview_utf8(&text, 31);
        assert!(truncated);
        assert!(preview.len() <= 31);
        assert!(preview.is_char_boundary(preview.len()));
    }

    #[test]
    fn head_tail_keeps_start_and_end() {
        let text = format!("HEAD_MARKER_{}_TAIL_ERROR", "x".repeat(500));
        let (preview, truncated) = truncate_head_tail_utf8(&text, 120);
        assert!(truncated);
        assert!(preview.contains("HEAD_MARKER_"));
        assert!(preview.contains("_TAIL_ERROR"));
    }
}
