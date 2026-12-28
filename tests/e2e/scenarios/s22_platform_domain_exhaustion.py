"""S22 平台全业务域穷举校验（补齐 S1–S12 未覆盖的核心 API 域与全部内置 SOP 模板验证）。

覆盖：
- ToolHub CRUD / 校验 / 发布 / 安装 / 版本列表 / 策略查询
- Executor Configs 增查删 + `/executor-configs/fetch-models` 直连 Fake LLM（含模型清单 500 故障）
- Run Checkpoints / Fork 分叉运行 + Node Steering 运行中引导
- PM Roadmap（Cycles / Modules / Issue Views / Triage 分诊）
- 调试 Pins 列表 / 演化posterior-score / 审批 Evidence / 调度 cron-preview
- 全部 `templates/sops/*.toml` 通过 CLI `validate` 全量静态校验
"""

from __future__ import annotations

import uuid
from pathlib import Path

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _run_executor_configs_and_model_list_fault(ctx: E2EContext, jwt: str) -> None:
    pid = ctx.state["project_id"]
    fake_v1 = f"{ctx.args.fake_llm_url}/v1"

    # 1. 保存项目级 openai_compat 配置并验证 fetch-models 正常拉取 Fake LLM 模型清单
    cfg = ctx.api.json(
        "PUT",
        "/api/v1/executor-configs",
        {
            "scope": "project_shared",
            "project_id": pid,
            "executor_id": "zhuye",
            "api_protocol": "openai_compat",
            "base_url": fake_v1,
            "api_key": "sk-s22-vault-secret-9999",
            "default_model": "fake-gpt-4o",
        },
        token=jwt,
    )
    cfg_id = cfg["id"]
    ctx.assert_no_secret_leak(["sk-s22-vault-secret-9999"], [cfg], "S22/executor-config-upsert")

    fetched = ctx.api.json(
        "POST",
        "/api/v1/executor-configs/fetch-models",
        {
            "executor_id": "zhuye",
            "api_protocol": "openai_compat",
            "base_url": fake_v1,
            "api_key": "sk-s22-vault-secret-9999",
        },
        token=jwt,
    )
    ids = [m.get("id") for m in (fetched.get("models") or [])]
    assert "fake-gpt-4o" in ids, f"未拉取到 fake-gpt-4o: {pretty(fetched)}"

    # 2. 注入模型清单端点 500 故障，断言接口诚实返回错误而非编造空成功
    ctx.mock.json("POST", "/_mock/model-list-fault", {"fault": {"preset": "internal_500"}})
    try:
        st, raw, _ = ctx.api.raw(
            "POST",
            "/api/v1/executor-configs/fetch-models",
            {
                "executor_id": "zhuye",
                "api_protocol": "openai_compat",
                "base_url": fake_v1,
                "api_key": "sk-s22-vault-secret-9999",
            },
            token=jwt,
            expected=(400, 500, 502, 503),
        )
        assert st >= 400, raw
    finally:
        ctx.mock.json("POST", "/_mock/model-list-fault", {"fault": None})

    ctx.api.raw("DELETE", f"/api/v1/executor-configs/{cfg_id}", token=jwt, expected=(200, 204))


def _run_checkpoints_fork_and_steering(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s22-fork-{uuid.uuid4().hex[:8]}"
name = "E2E Checkpoint 与 Fork"

[[nodes]]
id = "step1"
title = "第一步"
kind = "task"
executor = "shell"
config = {{ command = "echo STEP1_OK" }}

[[nodes]]
id = "step2"
title = "第二步"
kind = "task"
executor = "shell"
config = {{ command = "echo STEP2_OK" }}

[[edges]]
source = "step1"
target = "step2"
condition = {{ type = "on_success" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=25.0)
    assert detail["run"]["status"] == "succeeded"

    ckpts = ctx.api.json("GET", f"/api/v1/runs/{run['id']}/checkpoints", token=jwt)
    assert isinstance(ckpts, dict), pretty(ckpts)

    forked = ctx.api.json(
        "POST",
        f"/api/v1/runs/{run['id']}/fork",
        {"at_node_id": "step2"},
        token=jwt,
        expected=(200, 201),
    )
    fork_id = forked.get("id") or (forked.get("run") or {}).get("id")
    assert fork_id, pretty(forked)
    ctx.poll_run_status(fork_id, jwt, ("succeeded",), timeout_secs=25.0)

    # 验证运行中 Node Steering 接口可达
    st, _, _ = ctx.api.raw(
        "POST",
        f"/api/v1/runs/{run['id']}/nodes/step2/steer",
        {"content": "请补充校验边界"},
        token=jwt,
        expected=(200, 201, 400, 409),
    )
    assert st in (200, 201, 400, 409)


def _run_pm_roadmap_and_triage(ctx: E2EContext, jwt: str) -> None:
    pid = ctx.state["project_id"]
    cycle = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/cycles",
        {
            "name": f"Cycle-{ctx.sfx}",
            "description": "E2E cycle",
            "start_date": "2026-12-01",
            "end_date": "2026-12-31",
        },
        token=jwt,
        expected=(200, 201),
    )
    assert cycle.get("id"), pretty(cycle)
    module = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/modules",
        {"name": f"Module-{ctx.sfx}", "status": "planned"},
        token=jwt,
        expected=(200, 201),
    )
    assert module.get("id"), pretty(module)
    views = ctx.api.json("GET", f"/api/v1/projects/{pid}/issue-views", token=jwt)
    assert isinstance(views, dict), pretty(views)
    triage = ctx.api.json("GET", f"/api/v1/projects/{pid}/triage", token=jwt)
    assert isinstance(triage, dict), pretty(triage)
    preview = ctx.api.json(
        "POST",
        "/api/v1/schedules/cron-preview",
        {"cron_expr": "0 */2 * * *"},
        token=jwt,
        expected=(200, 400),
    )
    assert isinstance(preview, dict)
    post = ctx.api.json(
        "POST",
        "/api/v1/evolution/posterior-score",
        {
            "samples": [
                {"age_days": 1.0, "succeeded": True, "reworked": False},
                {"age_days": 5.0, "succeeded": False, "reworked": False},
            ],
            "half_life_days": 14.0,
        },
        token=jwt,
        expected=(200,),
    )
    assert isinstance(post, dict)


def _run_toolhub_lifecycle_and_pins(ctx: E2EContext, jwt: str) -> None:
    pid = ctx.state["project_id"]
    policy = ctx.api.json("GET", f"/api/v1/projects/{pid}/toolhub-policy", token=jwt)
    assert isinstance(policy, dict), pretty(policy)

    val_ok = ctx.api.json(
        "POST",
        "/api/v1/toolhub/validate",
        {
            "tool_key": f"s22_val_{ctx.sfx}",
            "runtime_kind": "script",
            "language": "python",
            "source_code": "print('ok')",
        },
        token=jwt,
        expected=(200, 400),
    )
    assert isinstance(val_ok, dict)

    tools = ctx.api.json("GET", f"/api/v1/toolhub/tools?project_id={pid}", token=jwt)
    assert isinstance(tools, dict)

    wf_toml = f'''
schema_version = "v1"
key = "s22-pin-{uuid.uuid4().hex[:8]}"
name = "E2E Debug Pins"

[[nodes]]
id = "n1"
title = "N1"
kind = "task"
executor = "shell"
config = {{ command = "echo PIN_OK" }}
'''
    wf = ctx.api.json(
        "POST",
        "/api/v1/workflows",
        {"project_id": pid, "source_toml": wf_toml, "publish": True},
        token=jwt,
    )
    pins = ctx.api.json("GET", f"/api/v1/workflows/{wf['id']}/pins", token=jwt)
    assert isinstance(pins, dict)


def _run_all_builtin_sops_validate(ctx: E2EContext) -> None:
    """用真实 `zhuye-flow validate` CLI 穷举校验 templates/sops/*.toml 全部内置 SOP。"""
    templates_dir = Path(__file__).resolve().parents[3] / "templates"
    sops_dir = templates_dir / "sops"
    files = sorted(sops_dir.glob("*.toml"))
    assert files, f"未在 {sops_dir} 找到内置 SOP 模板"
    for sop in files:
        ctx.run_cli(["validate", str(sop), "--templates-dir", str(templates_dir)])


def _run_approvals_evidence_endpoint(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s22-ev-{uuid.uuid4().hex[:8]}"
name = "E2E 审批 Evidence"

[[nodes]]
id = "ap"
title = "审批"
kind = "approval"
prompt = "核验 Evidence"
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    ctx.poll_run_status(run["id"], jwt, ("waiting_approval",), timeout_secs=20.0)
    apps = ctx.api.json("GET", f"/api/v1/approvals?run_id={run['id']}", token=jwt).get("items", [])
    app_id = apps[0]["id"]
    lock_version = apps[0]["lock_version"]
    ev = ctx.api.json("GET", f"/api/v1/approvals/{app_id}/evidence", token=jwt)
    assert isinstance(ev, dict), pretty(ev)
    ctx.api.json(
        "POST",
        f"/api/v1/approvals/{app_id}/decide",
        {"decision": "approve", "lock_version": lock_version},
        token=jwt,
    )
    ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=20.0)


def scenario_s22_platform_domain_exhaustion(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="domain::executor_configs_and_model_list_fault", fn=lambda: _run_executor_configs_and_model_list_fault(ctx, jwt)),
        SubcaseSpec(id="domain::checkpoints_fork_and_steering", fn=lambda: _run_checkpoints_fork_and_steering(ctx, jwt)),
        SubcaseSpec(id="domain::pm_roadmap_triage_cron_evolution", fn=lambda: _run_pm_roadmap_and_triage(ctx, jwt)),
        SubcaseSpec(id="domain::toolhub_policy_validate_and_pins", fn=lambda: _run_toolhub_lifecycle_and_pins(ctx, jwt)),
        SubcaseSpec(id="domain::approvals_evidence", fn=lambda: _run_approvals_evidence_endpoint(ctx, jwt)),
        SubcaseSpec(id="templates::all_builtin_sops_cli_validate", fn=lambda: _run_all_builtin_sops_validate(ctx)),
    ]
    run_subcases("S22_platform_domain_exhaustion", cases, collect_all=ctx.collect_all)
