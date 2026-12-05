import { describe, expect, it } from "vitest";
import { buildSimpleLineDiff, parseUnifiedDiff } from "./components/ui/DiffViewer";
import { getDictionariesForTest } from "./i18n/translations";
import { formatHashRoute, parseHashRoute } from "./utils/hashRoute";

describe("ZhuYe-Flow Web UI Primitives & Hash Routing", () => {
  it("enforces complete bilingual key parity across zh and en", () => {
    const dicts = getDictionariesForTest();
    const zhKeys = Object.keys(dicts.zh).sort();
    const enKeys = Object.keys(dicts.en).sort();
    expect(zhKeys).toEqual(enKeys);
    for (const k of zhKeys) {
      expect(dicts.zh[k as keyof typeof dicts.zh].trim().length).toBeGreaterThan(0);
      expect(dicts.en[k as keyof typeof dicts.en].trim().length).toBeGreaterThan(0);
    }
  });

  it("parses and formats URL hash routes accurately", () => {
    expect(parseHashRoute("#/runs/run_123")).toEqual({ tab: "runs", resourceId: "run_123" });
    expect(parseHashRoute("#/projects")).toEqual({ tab: "projects", resourceId: null });
    expect(parseHashRoute("#/unknown-tab")).toBeNull();
    expect(formatHashRoute("studio", "wf-1")).toBe("#/studio/wf-1");
    expect(formatHashRoute("workbench")).toBe("#/workbench");
  });

  it("parses unified git diffs and computes simple line diffs", () => {
    const diff = buildSimpleLineDiff("line1\nline2", "line1\nline2_updated\nline3", "src/app.ts");
    const files = parseUnifiedDiff(diff);
    expect(files).toHaveLength(1);
    expect(files[0].path).toBe("src/app.ts");
    expect(files[0].additions).toBe(2);
    expect(files[0].deletions).toBe(1);
  });
});
