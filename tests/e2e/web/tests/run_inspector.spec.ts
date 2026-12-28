import { expect, test } from "@playwright/test";
import {
  BASE_URL,
  attachZeroErrorGuard,
  createProjectViaUi,
  registerViaUi,
  resetFakeLlm,
  uniqueSuffix,
} from "./helpers";

test("W2: RunInspector 实时观测 + 结构化表单输入恢复 + 管理 Agent 面板与日志缓存", async ({
  page,
}) => {
  const guard = attachZeroErrorGuard(page);
  const sfx = uniqueSuffix();

  const { token } = await registerViaUi(page, sfx);
  const projectId = await createProjectViaUi(page, sfx);

  await resetFakeLlm(page, [
    {
      id: `web-mgr-complete-${sfx}`,
      match_contains: [`WEB_E2E_MGR_${sfx}`, "终态全量日志复盘任务"],
      steps: [
        {
          tool_calls: [
            {
              id: "call_web_mgr_done",
              name: "submit_manager_decision",
              arguments: {
                action: "complete",
                reason: "Web UI 端到端全部节点正常完成",
                summary: `### Web UI 终态复盘 ${sfx}\n所有节点运行正常。`,
                next_steps: ["确认线上指标"],
              },
            },
          ],
        },
        { text: "WEB_MGR_ACK" },
      ],
    },
  ]);

  const tomlSrc = `
schema_version = "v1"
key = "web-e2e-flow-${sfx}"
name = "Web E2E 交互与管理流 ${sfx}"

[manager]
enabled = true
harness = "zhuye"
model = "openai/fake-gpt-4o"
prompt = "WEB_E2E_MGR_${sfx}"
max_interventions = 2

[[nodes]]
id = "gate_input"
title = "交互输入节点"
kind = "task"
executor = "shell"
config = { command = "echo INPUT_ENV={{ deploy_env }}" }

[nodes.interaction.before_input]
prompt = "请选择本次 Web E2E 验证环境"

[[nodes.interaction.before_input.fields]]
name = "deploy_env"
label = "目标环境"
type = "select"
options = ["staging", "prod-canary"]
required = true
promote_to_var = true

[[nodes]]
id = "verify_step"
title = "验证步骤"
kind = "task"
executor = "shell"
config = { command = "echo VERIFY_STEP_OK" }
`;

  const wfResp = await page.request.post(`${BASE_URL}/api/v1/workflows`, {
    headers: { Authorization: `Bearer ${token}` },
    data: { project_id: projectId, source_toml: tomlSrc, publish: true },
  });
  expect(wfResp.ok(), `创建工作流失败: ${await wfResp.text()}`).toBeTruthy();
  const wf = await wfResp.json();

  const runResp = await page.request.post(`${BASE_URL}/api/v1/workflows/${wf.id}/runs`, {
    headers: { Authorization: `Bearer ${token}` },
    data: { inputs: {}, skip_preflight: true },
  });
  expect(runResp.ok(), `触发运行失败: ${await runResp.text()}`).toBeTruthy();

  // 进入 RunInspector 页面观察实时状态推进到等待人工输入
  await page.getByRole("button", { name: "运行监控" }).click();
  await expect(page.getByText(/等待人工输入：#gate_input/)).toBeVisible();

  // 在真实交互表单中选择环境并提交继续
  await page.getByLabel(/目标环境/).selectOption("staging");
  await page.getByRole("button", { name: /提交(?:输入|编辑)并继续/ }).click();

  // 等待 Run 完成后切换管理 Agent Tab 校验汇总、介入时间线、双态汇报缓存与下载链接
  await expect(page.locator("span.zf-badge", { hasText: /^succeeded$/ }).first()).toBeVisible({
    timeout: 30_000,
  });
  await page.getByRole("button", { name: /管理 Agent/ }).click();

  await expect(page.getByText(`Web UI 终态复盘 ${sfx}`).first()).toBeVisible();
  await expect(page.getByText("缓存汇报 2（正常 2 / 失败 0）")).toBeVisible();
  await expect(page.getByRole("link", { name: /下载 node_reports\.jsonl/ })).toBeVisible();

  // 筛选正常 (ok) 并在汇报日志缓存卡片内展开日志摘录
  const cacheCard = page.locator(".zf-card").filter({ hasText: "节点汇报日志缓存" });
  await cacheCard.getByRole("button", { name: "正常 (ok)" }).click();
  await cacheCard.getByText("展开日志").first().click();
  await expect(cacheCard.getByText(/INPUT_ENV=staging/)).toBeVisible();

  // 遍历工作区与产物 Tab 确保无白屏与 JS 异常
  await page.getByRole("button", { name: "工作区 & Diff & 终端" }).click();
  await page.getByRole("button", { name: /运行产物与预览/ }).click();

  guard.assertZeroErrors();
});
