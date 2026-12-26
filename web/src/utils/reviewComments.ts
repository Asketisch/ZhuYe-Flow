import { useCallback, useEffect, useState } from "react";

export interface ReviewCommentItem {
  id: string;
  filePath: string;
  side: "old" | "new";
  lineNumber: number;
  codeLine: string;
  text: string;
}

/** 计算安全的 Markdown 代码围栏（避开代码行本身包含的反引号序列）。 */
function safeFence(content: string): string {
  const matches = content.match(/`+/g);
  const maxLen = matches ? Math.max(...matches.map((m) => m.length)) : 0;
  return "`".repeat(Math.max(3, maxLen + 1));
}

/** 将行级差异批注集合聚合为可注入 Agent 引导或驳回反馈的 Markdown 文本。 */
export function formatReviewMarkdown(comments: ReviewCommentItem[]): string {
  if (comments.length === 0) return "";
  const blocks: string[] = [`## 代码审查批注 (${comments.length})`];
  comments.forEach((c, idx) => {
    const sideLabel = c.side === "old" ? "旧行" : "新行";
    const loc = `\`${c.filePath}\` (${sideLabel} L${c.lineNumber})`;
    blocks.push(`\n### ${idx + 1}. ${loc}`);
    const cleanLine = c.codeLine.replace(/\r?\n/g, " ");
    if (cleanLine.trim()) {
      const fence = safeFence(cleanLine);
      blocks.push(`${fence}text\n${cleanLine}\n${fence}`);
    }
    blocks.push(`> ${c.text.trim().replace(/\r?\n/g, "\n> ")}`);
  });
  return blocks.join("\n");
}

/** 将用户附加说明与代码差异批注块拼接为完整的二次迭代指令。 */
export function composeFeedbackWithReview(
  note: string,
  comments: ReviewCommentItem[],
): string {
  const reviewMd = formatReviewMarkdown(comments);
  const trimmed = note.trim();
  if (!reviewMd) return trimmed;
  if (!trimmed) return reviewMd;
  return `${trimmed}\n\n${reviewMd}`;
}

/**
 * 轻量作用域差异批注状态：当 `scopeKey`（如 Run ID / Sandbox ID）变更时自动清空，
 * 避免将上一个运行环境的批注误发送至当前运行。
 */
export function useReviewComments(scopeKey: string | null | undefined) {
  const [comments, setComments] = useState<ReviewCommentItem[]>([]);

  useEffect(() => {
    setComments([]);
  }, [scopeKey]);

  const addComment = useCallback((item: Omit<ReviewCommentItem, "id">) => {
    const trimmed = item.text.trim();
    if (!trimmed) return;
    setComments((prev) => [
      ...prev,
      {
        ...item,
        text: trimmed,
        id: `${item.filePath}:${item.side}:${item.lineNumber}:${Date.now()}:${Math.random().toString(36).slice(2, 6)}`,
      },
    ]);
  }, []);

  const removeComment = useCallback((id: string) => {
    setComments((prev) => prev.filter((c) => c.id !== id));
  }, []);

  const clearComments = useCallback(() => {
    setComments([]);
  }, []);

  return {
    comments,
    reviewMarkdown: formatReviewMarkdown(comments),
    addComment,
    removeComment,
    clearComments,
  };
}
