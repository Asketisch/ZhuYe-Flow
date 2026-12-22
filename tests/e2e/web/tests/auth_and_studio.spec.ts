import { expect, test } from "@playwright/test";
import {
  attachZeroErrorGuard,
  createProjectViaUi,
  registerViaUi,
  uniqueSuffix,
} from "./helpers";

test("W1: 注册登录 + Studio 双向编排（含管理 Agent 配置同步 TOML）+ 发布并触发运行", async ({
  page,
}) => {
  const guard = attachZeroErrorGuard(page);
  const sfx = uniqueSuffix();

  await registerViaUi(page, sfx);
  await createProjectViaUi(page, sfx);

  // 进入 Studio 编排页面并配置工作流级管理 Agent
  await page.getByRole("button", { name: "流程编排" }).click();
  await page.getByRole("button", { name: /工作流设置/ }).click();

  await page.getByLabel(/启用工作流级管理 Agent/).check();
  const harnessSelect = page
    .locator("label")
    .filter({ hasText: "Harness" })
    .locator("select");
  await harnessSelect.selectOption("mock");
  await page.getByPlaceholder("可选，如 mock").fill("mock");
  await page.getByRole("button", { name: "完成" }).click();

  await expect(page.getByRole("button", { name: /工作流设置 · 管理Agent✓/ })).toBeVisible();

  // 切换到 TOML 双向编排视图，断言 [manager] 段已无损同步生成
  await page.getByRole("button", { name: "TOML 双向编排" }).click();
  const tomlArea = page.locator("textarea").first();
  await expect(tomlArea).toHaveValue(/\[manager\]/);
  await expect(tomlArea).toHaveValue(/enabled\s*=\s*true/);

  // 发布并触发运行（mock 模式下无需外部模型）
  await page.getByRole("button", { name: "发布版本" }).click();
  await expect(page.getByText(/已发布修订/)).toBeVisible();

  await page.getByRole("button", { name: "触发运行" }).click();
  // 应自动跳转到 RunInspector 视图并显示实时事件 Tab
  await expect(page.getByRole("button", { name: /实时事件与轨迹/ })).toBeVisible();

  guard.assertZeroErrors();
});
