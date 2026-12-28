/// <reference types="vite/client" />
// @ts-expect-error Vitest 在 Node 环境运行，仓库未引入 @types/node
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { getDictionariesForTest } from "./i18n/translations";
import runInspectorSrc from "./pages/RunInspectorPage.tsx?raw";

describe("Theme token parity & model config i18n guard", () => {
  it("defines popup, row, alpha border tokens and color-scheme in both dark and light themes", () => {
    const tokensCss: string = readFileSync(new URL("./theme/tokens.css", import.meta.url), "utf8");
    const lightStart = tokensCss.indexOf('[data-theme="light"]');
    expect(lightStart).toBeGreaterThan(0);
    const lightEnd = tokensCss.indexOf("}", lightStart);
    const darkBlock = tokensCss.slice(0, lightStart);
    const lightBlock = tokensCss.slice(lightStart, lightEnd + 1);

    const requiredTokens = [
      "color-scheme:",
      "--surface-popup:",
      "--surface-row:",
      "--border-alpha-sm:",
      "--border-alpha-md:",
      "--border-alpha-lg:",
    ];
    for (const token of requiredTokens) {
      expect(darkBlock, `dark theme missing ${token}`).toContain(token);
      expect(lightBlock, `light theme missing ${token}`).toContain(token);
    }
    expect(lightBlock).toContain("color-scheme: light;");
    expect(lightBlock).toContain("--surface-popup: #ffffff;");
    expect(tokensCss).toContain(".zf-select option");
  });

  it("keeps zh and en translation dictionaries in strict key parity", () => {
    const dicts = getDictionariesForTest();
    const zhKeys = Object.keys(dicts.zh).sort();
    const enKeys = Object.keys(dicts.en).sort();
    expect(enKeys).toEqual(zhKeys);
    expect(dicts.zh.modelCfgFetchBtn).toBe("拉取模型");
    expect(dicts.en.modelCfgFetchBtn).toBe("Fetch Models");
  });

  it("avoids undefined --accent-color fallback in RunInspectorPage", () => {
    expect(runInspectorSrc).not.toContain("--accent-color");
  });
});
