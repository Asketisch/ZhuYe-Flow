import { expect, test } from "@playwright/test";
import {
  attachZeroErrorGuard,
  createProjectViaUi,
  registerViaUi,
  uniqueSuffix,
} from "./helpers";

/**
 * W3: 穷举遍历全部其余 9 个平台页面（加上 W1/W2 已覆盖的 Auth/Projects/Studio/RunInspector，
 * 实现 web/src/pages/ 13/13 页面零控制台错误、零未捕获异常、零白屏与基础交互断言）。
 */
test("W3: 全平台 13 页面可达性与零报错巡检", async ({ page }) => {
  // 非管理员成员访问治理页时，前端主动探测 3 个管理员接口并 .catch() 降级为空列表
  const guard = attachZeroErrorGuard(page, [
    { status: 403, url: /\/api\/v1\/platform\/hosts$/ },
    { status: 403, url: /\/api\/v1\/business-domain-report/ },
    { status: 403, url: /\/api\/v1\/users$/ },
  ]);
  const sfx = uniqueSuffix();

  await registerViaUi(page, sfx);
  await createProjectViaUi(page, sfx);

  const pages: Array<{ nav: string; label: string }> = [
    { nav: "AI 工作台", label: "WorkbenchPage" },
    { nav: "待我确认", label: "ApprovalsPage" },
    { nav: "需求看板", label: "IssuesPage" },
    { nav: "总览分析", label: "DashboardPage" },
    { nav: "沙盒环境", label: "SandboxesPage" },
    { nav: "知识与市场", label: "MarketsKnowledgePage" },
    { nav: "机器与进化", label: "OpsCenterPage" },
    { nav: "团队与资产", label: "CatalogVaultPage" },
    { nav: "个人与治理", label: "AccountGovernancePage" },
  ];

  for (const item of pages) {
    await test.step(`访问 ${item.label} (${item.nav})`, async () => {
      await page.getByRole("button", { name: item.nav }).first().click();
      await expect(page.locator("main, .zf-main, .zf-content").first()).toBeVisible();
      // 确保未渲染空白壳或 ErrorBoundary 崩溃文案
      const bodyText = await page.locator("body").innerText();
      expect(bodyText.trim().length, `${item.label} 页面内容为空`).toBeGreaterThan(0);
      expect(bodyText).not.toMatch(/Cannot read properties of undefined|Minified React error/i);
    });
  }

  guard.assertZeroErrors();
});
