"""S10 全节点交互控制：静态断点/结构化表单、动态断点、jump-targets/RollbackGit 与立即暂停。"""

from __future__ import annotations

import subprocess
from pathlib import Path

from lib.context import E2EContext


def _init_bare_git_repo(root: Path, name: str) -> Path:
    bare = root / f"{name}.git"
    seed = root / f"{name}_seed"
    bare.mkdir(parents=True, exist_ok=True)
    seed.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "--bare", str(bare)], check=True, capture_output=True)
    subprocess.run(["git", "clone", str(bare), str(seed)], check=True, capture_output=True)
    (seed / "README.md").write_text("# Interactive Git Repo\n", encoding="utf-8")
    for args in (
        ["config", "user.name", "E2E Tester"],
        ["config", "user.email", "e2e@zhuye.dev"],
        ["checkout", "-B", "main"],
        ["add", "."],
        ["commit", "-m", "init main"],
        ["push", "-u", "origin", "main"],
    ):
        subprocess.run(["git", *args], cwd=seed, check=True, capture_output=True)
    return bare


def scenario_s10_interactive_dag_controls(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    pid = ctx.state["project_id"]

    # 1. 静态断点（before_input 必填 select + promote_to_var + pause_after）+ 动态断点 + variables_patch 恢复
    ctx.reset_fake_llm(
        [
            {
                "id": "s10-impl-rule",
                "match_contains": ["S10_INTERACTIVE_TOKEN"],
                "steps": [
                    {
                        "tool_calls": [
                            {
                                "id": "call_s10_write",
                                "name": "write",
                                "arguments": {
                                    "path": "interactive_out.txt",
                                    "content": "interactive-ok\n",
                                },
                            }
                        ]
                    },
                    {
                        "tool_calls": [
                            {
                                "id": "call_s10_gate",
                                "name": "submit_gate_result",
                                "arguments": {"decision": "pass", "reason": "Interactive impl passed"},
                            }
                        ]
                    },
                    {"text": "S10_IMPL_DONE"},
                ],
            }
        ]
    )

    wf_toml = f'''
schema_version = "v1"
key = "e2e-interactive-s10-{ctx.sfx}"
name = "E2E 全节点交互控制流"

[sandbox]
driver = "passthrough"

[[nodes]]
id = "plan"
title = "规划确认"
kind = "task"
executor = "shell"
config = {{ command = "echo plan-env={{{{ env_choice }}}}" }}

[nodes.interaction]
pause_after = true

[nodes.interaction.before_input]
prompt = "请选择目标部署环境"

[[nodes.interaction.before_input.fields]]
name = "env_choice"
label = "部署环境"
type = "select"
options = ["staging", "canary"]
required = true
promote_to_var = true

[[nodes]]
id = "impl"
title = "Agent 实现"
kind = "agent"
harness = "zhuye"
model = "openai/fake-gpt-4o"
node_prompt = "S10_INTERACTIVE_TOKEN env={{{{ env_choice }}}} patch={{{{ patch_tag | default('none') }}}}"

[[nodes.artifact_outputs]]
name = "interactive_out"
path = "interactive_out.txt"
required = true
'''
    _, run = ctx.create_and_run_workflow(wf_toml, jwt, inputs={})
    run_id = run["id"]

    # 停在 plan 的 before_input
    wait_plan = ctx.poll_run_status(run_id, jwt, ("waiting_input",), timeout_secs=45.0)
    plan_lock = next(
        a["lock_version"]
        for a in wait_plan["approvals"]
        if a["node_id"] == "plan" and a["status"] == "pending"
    )

    # 缺少必填字段必须返回 400
    ctx.api.raw(
        "POST",
        f"/api/v1/runs/{run_id}/nodes/plan/input",
        {"action": "submit", "values": {}, "lock_version": plan_lock},
        token=jwt,
        expected=(400, 422),
    )

    # 合法提交 env_choice=staging -> plan 执行完毕后命中 pause_after 停在 paused
    ctx.api.json(
        "POST",
        f"/api/v1/runs/{run_id}/nodes/plan/input",
        {"action": "submit", "values": {"env_choice": "staging"}, "lock_version": plan_lock},
        token=jwt,
    )
    paused_after_plan = ctx.poll_run_status(run_id, jwt, ("paused",), timeout_secs=45.0)
    assert any(
        n["node_id"] == "plan" and n["status"] == "paused"
        for n in paused_after_plan["node_runs"]
    ), paused_after_plan["node_runs"]
    plan_pause_lock = next(
        a["lock_version"]
        for a in paused_after_plan["approvals"]
        if a["node_id"] == "plan" and a["status"] == "pending"
    )

    # 动态挂载下游 impl 的执行前断点，放行 plan 后断点
    ctx.api.json(
        "PUT",
        f"/api/v1/runs/{run_id}/breakpoints",
        {"before": ["impl"], "after": []},
        token=jwt,
    )
    ctx.api.json(
        "POST",
        f"/api/v1/runs/{run_id}/nodes/plan/input",
        {"action": "continue", "lock_version": plan_pause_lock},
        token=jwt,
    )
    paused_before_impl = ctx.poll_run_status(run_id, jwt, ("paused",), timeout_secs=45.0)
    assert any(
        n["node_id"] == "impl" and n["status"] == "paused"
        for n in paused_before_impl["node_runs"]
    ), paused_before_impl["node_runs"]

    # 摘除动态断点并携带 variables_patch 恢复，验证下游 Agent Prompt 真实收到 env=staging 和 patch=hotfix-42
    ctx.api.json(
        "PUT",
        f"/api/v1/runs/{run_id}/breakpoints",
        {"before": [], "after": []},
        token=jwt,
    )
    ctx.api.json(
        "POST",
        f"/api/v1/runs/{run_id}/resume",
        {"variables_patch": {"patch_tag": "hotfix-42"}, "feedback": "apply hotfix", "node_id": "impl"},
        token=jwt,
    )
    done_detail = ctx.poll_run_status(run_id, jwt, ("succeeded",), timeout_secs=60.0)
    assert done_detail["run"]["status"] == "succeeded"

    reqs = ctx.get_fake_requests()
    assert any(
        "env=staging" in r["last_user_text"] and "patch=hotfix-42" in r["last_user_text"]
        for r in reqs
    ), f"下游 Agent 未收到 promote_to_var 或 variables_patch: {reqs}"

    # 2. 前置节点跳转候选查询 + RollbackGit 回滚（含陈旧产物 is_stale 与 git.workspace_rolled_back 事件）
    bare_repo = _init_bare_git_repo(Path(ctx.args.workdir), f"s10-git-{ctx.sfx}")
    git_repo = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/repositories",
        {
            "name": f"s10-bare-{ctx.sfx}",
            "repo_url": f"file://{bare_repo}",
            "default_branch": "main",
            "work_branch_prefix": "flow/",
        },
        token=jwt,
    )
    git_wf_toml = f'''
schema_version = "v1"
key = "e2e-s10-git-rollback-{ctx.sfx}"
name = "E2E RollbackGit 跳转流"

[metadata]
repository_ref = "{git_repo['name']}"
default_base_branch = "main"

[sandbox]
driver = "passthrough"

[[nodes]]
id = "node_a"
title = "步骤 A 提交 1"
kind = "task"
executor = "shell"
config = {{ command = "git config user.name Tester && git config user.email t@z.dev && echo v1 > a.txt && git add a.txt && git commit -m commit-a" }}

[[nodes]]
id = "node_b"
title = "步骤 B 写入脏文件并产出"
kind = "task"
executor = "shell"
config = {{ command = "echo dirty > dirty_untracked.txt && echo b-art > b_out.txt" }}

[[nodes.artifact_outputs]]
name = "b_out"
path = "b_out.txt"
required = true

[nodes.interaction]
pause_after = true

[[nodes]]
id = "node_c"
title = "步骤 C 检查工作区"
kind = "task"
executor = "shell"
config = {{ command = "if test -f dirty_untracked.txt; then echo DIRTY_PRESENT; else echo CLEAN_AFTER_ROLLBACK; fi" }}
'''
    _, git_run = ctx.create_and_run_workflow(
        git_wf_toml,
        jwt,
        extra={"repository_id": git_repo["id"], "base_branch": "main"},
    )
    git_run_id = git_run["id"]

    # 停在 node_b 的 pause_after，确认 node_a 已记录 git_head_sha 且 node_b 产物已归档
    paused_b = ctx.poll_run_status(git_run_id, jwt, ("paused",), timeout_secs=60.0)
    node_a_row = next(n for n in paused_b["node_runs"] if n["node_id"] == "node_a")
    assert node_a_row.get("git_head_sha"), f"node_a 未记录 git_head_sha: {node_a_row}"

    targets = ctx.api.json(
        "GET", f"/api/v1/runs/{git_run_id}/nodes/node_b/jump-targets", token=jwt
    )["items"]
    target_map = {t["node_id"]: t for t in targets}
    assert "node_a" in target_map and target_map["node_a"]["git_head_sha"], targets
    assert set(target_map["node_a"]["reset_nodes"]) >= {"node_a", "node_b", "node_c"}, targets
    assert int(target_map["node_a"]["stale_artifact_count"]) >= 1, targets

    # 选择 rollback_git 回跳到 node_a，且动态移除 node_b 断点？不对：node_b 有静态 pause_after，需放行一次
    # 直接使用 jump_to(node_a, rollback_git) 后重新推进并在 node_b 暂停时核查陈旧产物与回滚事件
    jump_resp = ctx.api.json(
        "POST",
        f"/api/v1/runs/{git_run_id}/jump",
        {
            "from_node_id": "node_b",
            "target_node_id": "node_a",
            "reason": "RollbackGit verification",
            "workspace_policy": "rollback_git",
        },
        token=jwt,
    )
    assert jump_resp["ok"] and not jump_resp["deferred"], jump_resp

    # 等回滚并重新执行完 node_a + node_b 后再次停在 node_b pause_after
    re_paused = ctx.poll_run_status(git_run_id, jwt, ("paused",), timeout_secs=60.0)
    stale_arts = [a for a in re_paused.get("artifacts", []) if a.get("is_stale")]
    assert len(stale_arts) >= 1, f"回跳后旧产物未标记 is_stale=true: {re_paused.get('artifacts')}"

    events = ctx.list_run_events(git_run_id, jwt)
    ev_types = {e["event_type"] for e in events}
    assert "git.workspace_rolled_back" in ev_types, f"事件流缺少 git.workspace_rolled_back: {sorted(ev_types)}"

    # 放行 node_b 跑完 node_c 收尾
    node_b_lock = next(
        a["lock_version"]
        for a in re_paused["approvals"]
        if a["node_id"] == "node_b" and a["status"] == "pending"
    )
    ctx.api.json(
        "POST",
        f"/api/v1/runs/{git_run_id}/nodes/node_b/input",
        {"action": "continue", "lock_version": node_b_lock},
        token=jwt,
    )
    git_done = ctx.poll_run_status(git_run_id, jwt, ("succeeded",), timeout_secs=45.0)
    assert git_done["run"]["status"] == "succeeded"

    # 3. 立即暂停（pause_mode = "immediate"）与带补丁恢复快速完成
    imm_toml = f'''
schema_version = "v1"
key = "e2e-s10-immediate-pause-{ctx.sfx}"
name = "E2E 立即暂停恢复流"

[[nodes]]
id = "long_step"
title = "可立即中断长耗时步骤"
kind = "task"
executor = "shell"
config = {{ command = "if test '{{{{ fast_resume | default('0') }}}}' = '1'; then echo FAST_OK; else sleep 20 && echo SLOW_END; fi" }}
'''
    _, imm_run = ctx.create_and_run_workflow(imm_toml, jwt)
    imm_run_id = imm_run["id"]
    ctx.poll_run_status(imm_run_id, jwt, ("running",), timeout_secs=20.0)
    pause_res = ctx.api.json(
        "POST",
        f"/api/v1/runs/{imm_run_id}/pause",
        {"mode": "immediate"},
        token=jwt,
    )
    assert pause_res["mode"] == "immediate", pause_res
    imm_paused = ctx.poll_run_status(imm_run_id, jwt, ("paused",), timeout_secs=20.0)
    assert imm_paused["run"]["status"] == "paused"

    ctx.api.json(
        "POST",
        f"/api/v1/runs/{imm_run_id}/resume",
        {"variables_patch": {"fast_resume": "1"}, "node_id": "long_step"},
        token=jwt,
    )
    imm_done = ctx.poll_run_status(imm_run_id, jwt, ("succeeded",), timeout_secs=30.0)
    stdout = imm_done["run"]["variables"]["nodes"]["long_step"]["stdout"]
    assert "FAST_OK" in stdout, imm_done["run"]["variables"]
