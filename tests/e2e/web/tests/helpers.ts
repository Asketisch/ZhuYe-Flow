import { expect, type Page } from "@playwright/test";

export const BASE_URL = process.env.E2E_BASE_URL || "http://127.0.0.1:8080";
export const FAKE_LLM_URL = process.env.E2E_FAKE_LLM_URL || "";

export interface ErrorGuard {
  assertZeroErrors: () => void;
}

export interface AllowedHttpError {
  status: number;
  url: RegExp;
}

/** 监控页面全程 JS 运行时异常与 console.error，零容错断言（支持按需声明显式预期的负向状态）。 */
export function attachZeroErrorGuard(
  page: Page,
  ignoreHttp: AllowedHttpError[] = [],
): ErrorGuard {
  const pageErrors: string[] = [];
  const consoleErrors: string[] = [];

  page.on("pageerror", (err) => {
    pageErrors.push(err.message || String(err));
  });
  page.on("console", (msg) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    const locUrl = msg.location()?.url || "";
    // 仅忽略浏览器对 favicon.ico 的默认探测 404，以及首屏未登录探测 HttpOnly 会话的 /api/v1/auth/me 401
    if (text.includes("favicon.ico") || locUrl.endsWith("/favicon.ico")) return;
    if (text.includes("401") && locUrl.endsWith("/api/v1/auth/me")) return;
    if (ignoreHttp.some((rule) => text.includes(String(rule.status)) && rule.url.test(locUrl))) {
      return;
    }
    consoleErrors.push(locUrl ? `${text} (${locUrl})` : text);
  });

  return {
    assertZeroErrors() {
      expect(pageErrors, `页面发生未捕获异常: ${pageErrors.join(" | ")}`).toEqual([]);
      expect(consoleErrors, `页面输出 console.error: ${consoleErrors.join(" | ")}`).toEqual([]);
    },
  };
}

/** 生成本次用例唯一的随机后缀。 */
export function uniqueSuffix(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
}

/** 通过真实登录页表单注册管理员账号并进入主应用界面。 */
export async function registerViaUi(page: Page, suffix: string): Promise<{
  email: string;
  token: string;
}> {
  const email = `web-e2e-${suffix}@example.com`;
  await page.goto(BASE_URL);
  await page.getByRole("button", { name: "没有账号？去注册" }).click();

  const inputs = page.locator("form input");
  await inputs.nth(0).fill(`Web E2E ${suffix}`);
  await inputs.nth(1).fill(email);
  await inputs.nth(2).fill("Password123!");
  const regRespPromise = page.waitForResponse(
    (resp) => resp.url().endsWith("/api/v1/auth/register") && resp.request().method() === "POST",
  );
  await page.getByRole("button", { name: "注册", exact: true }).click();
  const regResp = await regRespPromise;
  expect(regResp.ok(), "注册接口应返回成功").toBeTruthy();
  const regBody = (await regResp.json()) as { access_token?: string };

  await expect(page.getByText("项目与仓库")).toBeVisible();
  const stored = await page.evaluate(() => localStorage.getItem("zf_access_token"));
  expect(stored, "会话令牌不得持久化在 localStorage").toBeNull();
  expect(regBody.access_token, "注册响应应包含供 API/CLI 使用的 access_token").toBeTruthy();
  return { email, token: regBody.access_token! };
}

/** 在 ProjectsPage 通过 UI 新建项目并获取其 ID。 */
export async function createProjectViaUi(page: Page, suffix: string): Promise<string> {
  await page.getByRole("button", { name: "项目与仓库" }).click();
  await page.getByPlaceholder("slug (如 core-backend)", { exact: true }).fill(`web-proj-${suffix}`);
  await page.getByPlaceholder("项目名称", { exact: true }).fill(`Web E2E 项目 ${suffix}`);
  await page.getByRole("button", { name: "创建项目", exact: true }).click();
  await expect(page.locator(".zf-card").filter({ hasText: `web-proj-${suffix}` }).first()).toBeVisible();

  const resp = await page.request.get(`${BASE_URL}/api/v1/projects`);
  expect(resp.ok()).toBeTruthy();
  const data = await resp.json();
  const match = (data.items as Array<{ id: string; slug: string }>).find(
    (p) => p.slug === `web-proj-${suffix}`
  );
  expect(match, "刚创建的项目应可通过 API 查询到").toBeTruthy();
  return match!.id;
}

/** 预置 Fake LLM 剧本规则（仅在 FAKE_LLM_URL 存在时生效）。 */
export async function resetFakeLlm(page: Page, rules: unknown[]): Promise<void> {
  if (!FAKE_LLM_URL) {
    throw new Error("缺少 E2E_FAKE_LLM_URL 环境变量");
  }
  const rst = await page.request.post(`${FAKE_LLM_URL}/_mock/reset`, {
    data: { clear_rules: true },
  });
  expect(rst.ok()).toBeTruthy();
  if (rules.length > 0) {
    const sce = await page.request.post(`${FAKE_LLM_URL}/_mock/scenario`, {
      data: { mode: "replace", rules },
    });
    expect(sce.ok()).toBeTruthy();
  }
}
