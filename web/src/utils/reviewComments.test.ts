import { describe, expect, it } from "vitest";
import { composeFeedbackWithReview, formatReviewMarkdown } from "./reviewComments";

describe("reviewComments", () => {
  it("escapes triple backticks safely inside fenced code lines", () => {
    const md = formatReviewMarkdown([
      {
        id: "1",
        filePath: "src/doc.ts",
        side: "new",
        lineNumber: 42,
        codeLine: "+const sample = '```js';",
        text: "请避免硬编码围栏字符",
      },
    ]);
    expect(md).toContain("````text");
    expect(md).toContain("`src/doc.ts` (新行 L42)");
    expect(md).toContain("> 请避免硬编码围栏字符");
  });

  it("composes optional user note with review bundle", () => {
    const out = composeFeedbackWithReview("请按批注修正", [
      {
        id: "2",
        filePath: "src/a.rs",
        side: "old",
        lineNumber: 9,
        codeLine: "-unwrap()",
        text: "改为显式错误处理",
      },
    ]);
    expect(out.startsWith("请按批注修正\n\n## 代码审查批注 (1)")).toBe(true);
    expect(out).toContain("旧行 L9");
  });
});
