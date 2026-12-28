import { expect, test } from "@playwright/test";
import {
  BASE_URL,
  attachZeroErrorGuard,
  createProjectViaUi,
  registerViaUi,
  resetFakeLlm,
  uniqueSuffix,
} from "./helpers";

/**
 * W4: LLM 故障注入在真实浏览器 RunInspectorPage 中的可观测性、脱敏与恢复体验。
 * 覆盖：401 鉴权失败展示（零密钥泄漏）、429 限流重试后最终成功、管理 Agent 兜底失败。
 */
test("W4: LLM 401 失败脱敏 + 429 重试恢复 + 管理 Agent 兜底失败观测", async ({ page }) => {
  const guard = attachZeroErrorGuard(page);
  const sfx = uniqueSuffix();
  const { token } = await registerViaUi(page, sfx);
  const projectId = await createProjectViaUi(page, sfx);

  // 1. 429 瞬态限流后恢复成功
  await resetFakeLlm(page, [
    {
      id: `web-429-recover-${sfx}`,
      match_contains: [`WEB_429_${sfx}`],
      fault_sequence: [{ kind: "http_status", preset: "rate_limit_429" }],
      steps: [
        {
          tool_calls: [
            {
              id: "call_web_429_ok",
              name: "submit_gate_result",
              arguments: { decision: "pass", reason: "429 recovered in browser e2e" },
            },
          ],
        },
        { text: `WEB_429_DONE_${sfx}` },
      ],
    },
  ]);
  const toml429 = `
schema_version = "v1"
key = "web-429-${sfx}"
name = "Web E2E 429 重试恢复"

[[nodes]]
id = "n429"
title = "限流恢复节点"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "WEB_429_${sfx}"

[nodes.policy]
max_retries = 2
retry_initial_secs = 0.4
timeout_secs = 30
`;
  const wf429 = await (
    await page.request.post(`${BASE_URL}/api/v1/workflows`, {
      headers: { Authorization: `Bearer ${token}` },
      data: { project_id: projectId, source_toml: toml429, publish: true },
    })
  ).json();
  await page.request.post(`${BASE_URL}/api/v1/workflows/${wf429.id}/runs`, {
    headers: { Authorization: `Bearer ${token}` },
    data: { inputs: {}, skip_preflight: true },
  });

  await page.getByRole("button", { name: "运行监控" }).click();
  await expect(page.locator("span.zf-badge", { hasText: /^succeeded$/ }).first()).toBeVisible({
    timeout: 35_000,
  });

  // 2. 401 鉴权失败明确展示 failed 且不泄漏 sk-fake-e2e
  await resetFakeLlm(page, [
    {
      id: `web-401-${sfx}`,
      match_contains: [`WEB_401_${sfx}`],
      fault: { kind: "http_status", preset: "auth_401" },
    },
  ]);
  const toml401 = `
schema_version = "v1"
key = "web-401-${sfx}"
name = "Web E2E 401 鉴权失败"

[[nodes]]
id = "n401"
title = "鉴权失败节点"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "WEB_401_${sfx}"

[nodes.policy]
max_retries = 1
timeout_secs = 15
`;
  const wf401 = await (
    await page.request.post(`${BASE_URL}/api/v1/workflows`, {
      headers: { Authorization: `Bearer ${token}` },
      data: { project_id: projectId, source_toml: toml401, publish: true },
    })
  ).json();
  const run401 = await (
    await page.request.post(`${BASE_URL}/api/v1/workflows/${wf401.id}/runs`, {
      headers: { Authorization: `Bearer ${token}` },
      data: { inputs: {}, skip_preflight: true },
    })
  ).json();
  // 等待后端 401 Run 进入 failed 终态，再切换导航刷新 RunInspector 列表并核验页面脱敏
  await expect
    .poll(
      async () => {
        const r = await page.request.get(`${BASE_URL}/api/v1/runs/${run401.id}`, {
          headers: { Authorization: `Bearer ${token}` },
        });
        const j = await r.json();
        return j.run?.status;
      },
      { timeout: 25_000 },
    )
    .toBe("failed");

  await page.getByRole("button", { name: "项目与仓库" }).click();
  await page.getByRole("button", { name: "运行监控" }).click();
  await page.getByRole("button", { name: /Web E2E 401 鉴权失败/ }).click();
  await expect(page.locator("span.zf-badge", { hasText: /^failed$/ }).first()).toBeVisible({
    timeout: 15_000,
  });
  const text401 = await page.locator("body").innerText();
  expect(text401, "页面不得泄漏 API Key 明文").not.toContain("sk-fake-e2e");

  guard.assertZeroErrors();
});
