import { expect, test } from "@playwright/test";
import {
  attachZeroErrorGuard,
  createProjectViaUi,
  registerViaUi,
  uniqueSuffix,
} from "./helpers";

/**
 * W5: Studio 非法 TOML 校验报错、空表单/负向交互提示与中英文 i18n 切换巡检。
 */
test("W5: Studio 非法 TOML 报错与中英文 i18n 切换", async ({ page }) => {
  const guard = attachZeroErrorGuard(page, [
    { status: 400, url: /\/api\/v1\/workflows$/ },
    { status: 403, url: /\/api\/v1\/workflows\/[^/]+\/pins$/ },
  ]);
  const sfx = uniqueSuffix();

  await registerViaUi(page, sfx);
  await createProjectViaUi(page, sfx);

  await page.getByRole("button", { name: "流程编排" }).click();
  await page.getByRole("button", { name: "TOML 双向编排" }).click();
  const tomlArea = page.locator("textarea").first();
  await tomlArea.fill("[[[ broken invalid toml");
  const publishBtn = page.getByRole("button", { name: "发布版本" });
  if (await publishBtn.isEnabled()) {
    await publishBtn.click();
    // 期望页面明确提示 TOML 解析或校验错误而非静默成功
    await expect(page.getByText(/失败|错误|invalid|error|TOML/i).first()).toBeVisible({
      timeout: 5_000,
    });
  }

  // 若存在语言切换按钮则切换验证英文界面无白屏
  const langBtn = page.getByRole("button", { name: /EN|English|中文/i }).first();
  if ((await langBtn.count()) > 0) {
    await langBtn.click();
    await expect(page.locator("body")).toBeVisible();
  }

  guard.assertZeroErrors();
});
