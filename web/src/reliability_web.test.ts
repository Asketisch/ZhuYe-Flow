import { describe, expect, it } from "vitest";
import { getDictionariesForTest } from "./i18n/translations";
import {
  dateTimeLocalToIso,
  isoToDateTimeLocal,
  isValidBareScriptName,
  parseWorkflowPackageJson,
} from "./utils/reliabilityHelpers";

describe("Reliability Guard Web Helpers", () => {
  it("converts ISO timestamps and datetime-local inputs cleanly", () => {
    expect(isoToDateTimeLocal(null)).toBe("");
    expect(isoToDateTimeLocal("invalid")).toBe("");
    expect(dateTimeLocalToIso("")).toBeNull();
    const local = isoToDateTimeLocal("2026-12-28T15:30:00.000Z");
    expect(local).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/);
    expect(dateTimeLocalToIso(local)).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:00\.000Z$/);
  });

  it("validates bare check_script filenames strictly", () => {
    expect(isValidBareScriptName("")).toBe(true);
    expect(isValidBareScriptName("check_queue.sh")).toBe(true);
    expect(isValidBareScriptName("probe-v1.py")).toBe(true);
    expect(isValidBareScriptName("../evil.sh")).toBe(false);
    expect(isValidBareScriptName("dir/check.sh")).toBe(false);
    expect(isValidBareScriptName("a\\b.sh")).toBe(false);
    expect(isValidBareScriptName("check.sh --arg")).toBe(false);
  });

  it("validates minimal .ifpkg JSON package contract", () => {
    expect(parseWorkflowPackageJson("{bad")).toBeNull();
    expect(parseWorkflowPackageJson(JSON.stringify({ manifest: {} }))).toBeNull();
    const valid = JSON.stringify({
      manifest: {
        schema_version: 1,
        format_version: 1,
        workflow_key: "demo",
        name: "Demo",
        created_at: "2026-12-28T00:00:00Z",
        sha256: "abc123",
      },
      canonical_toml: 'key = "demo"\n',
    });
    expect(parseWorkflowPackageJson(valid)?.manifest.workflow_key).toBe("demo");
  });

  it("includes bilingual labels for all reliability guard panels", () => {
    const dicts = getDictionariesForTest();
    const required = [
      "schemaSafeModeTitle",
      "schedGuardBtn",
      "mcpEventsTab",
      "pkgExportBtn",
      "pkgImportBtn",
      "suggestedPromptLabel",
    ] as const;
    for (const k of required) {
      expect(dicts.zh[k].length).toBeGreaterThan(0);
      expect(dicts.en[k].length).toBeGreaterThan(0);
    }
  });
});
