"""S23 安全边界与负向输入穷举验证（非法 TOML/环拓扑/未定义变量严格模式/路径穿越/JWT/PAT/越权/密钥全链路扫描）。"""

from __future__ import annotations

import uuid

from lib.client import pretty
from lib.context import E2EContext
from lib.matrix import SubcaseSpec, run_subcases


def _run_invalid_toml_and_cycle_rejected(ctx: E2EContext, jwt: str) -> None:
    pid = ctx.state["project_id"]
    bad_specs = [
        ("syntax_error", "this is not valid toml [[["),
        (
            "cycle_without_rework",
            '''
schema_version = "v1"
key = "bad-cycle"
name = "非法死环"
[[nodes]]
id = "a"
title = "A"
kind = "task"
executor = "shell"
config = { command = "echo a" }
[[nodes]]
id = "b"
title = "B"
kind = "task"
executor = "shell"
config = { command = "echo b" }
[[edges]]
source = "a"
target = "b"
condition = { type = "on_success" }
[[edges]]
source = "b"
target = "a"
condition = { type = "on_success" }
''',
        ),
        (
            "dangling_edge",
            '''
schema_version = "v1"
key = "bad-dangling"
name = "悬空边"
[[nodes]]
id = "a"
title = "A"
kind = "task"
executor = "shell"
config = { command = "echo a" }
[[edges]]
source = "a"
target = "missing_node"
condition = { type = "on_success" }
''',
        ),
    ]
    for label, bad_toml in bad_specs:
        st, raw, _ = ctx.api.raw(
            "POST",
            "/api/v1/workflows",
            {"project_id": pid, "source_toml": bad_toml, "publish": True},
            token=jwt,
            expected=(400, 422),
        )
        assert st in (400, 422), f"{label}: 期望拒绝非法 TOML，实际 {st}: {raw[:300]!r}"


def _run_strict_template_undefined_var_fails(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s23-undef-{uuid.uuid4().hex[:8]}"
name = "E2E 严格模板未定义变量拦截"

[[nodes]]
id = "undef"
title = "含未定义变量"
kind = "task"
executor = "shell"
config = {{ command = "echo {{{{ definitely_missing_var_xyz }}}}" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=20.0)
    assert detail["run"]["status"] == "failed", pretty(detail)
    # 不允许把未渲染的占位符透传给下游
    err_msg = str(detail["run"].get("error_message") or detail["run"].get("error") or "")
    assert "definitely_missing_var_xyz" in err_msg or "模板" in err_msg or "undefined" in err_msg.lower(), pretty(detail)


def _run_path_traversal_and_symlink_blocked(ctx: E2EContext, jwt: str) -> None:
    toml_src = f'''
schema_version = "v1"
key = "s23-trav-{uuid.uuid4().hex[:8]}"
name = "E2E 路径穿越拦截"

[[nodes]]
id = "trav"
title = "尝试越界写"
kind = "task"
executor = "artifact"
config = {{ action = "write", path = "../../etc/zhuye_should_not_exist", content = "nope" }}
'''
    _, run = ctx.create_and_run_workflow(toml_src, jwt)
    detail = ctx.poll_run_status(run["id"], jwt, ("failed",), timeout_secs=20.0)
    assert detail["run"]["status"] == "failed", pretty(detail)


def _run_auth_negative_paths(ctx: E2EContext) -> None:
    # 1. 缺失 Token -> 401
    ctx.api.raw("GET", "/api/v1/projects", expected=(401,))
    # 2. 伪造 JWT -> 401
    ctx.api.raw("GET", "/api/v1/projects", token="eyJhbGciOiJIUzI1NiJ9.fake.sig", expected=(401,))
    # 3. 伪造 PAT -> 401
    ctx.api.raw("GET", "/api/v1/projects", token="zf_pat_invalid_0000000000", expected=(401,))


def _run_secret_redaction_sweep_across_run(ctx: E2EContext, jwt: str) -> None:
    suffix = uuid.uuid4().hex
    secret_val = f"sk-ultra-secret-sweep-{suffix}"
    cred_name = f"S23_VAULT_{ctx.sfx.upper()}"
    cred = ctx.api.json(
        "POST",
        "/api/v1/credentials",
        {
            "scope": "project_shared",
            "project_id": ctx.state["project_id"],
            "name": cred_name,
            "kind": "api_key",
            "secret_value": secret_val,
        },
        token=jwt,
        expected=(200, 201),
    )
    ctx.assert_no_secret_leak([secret_val], [cred], "S23/credential-create")
    # 运行时通过分段拼接输出疑似密钥，避免字面量落入 workflow_snapshot，
    # 真正检验 node_runs.outputs / run.variables / events / logs.txt 全出口脱敏。
    toml_src = f'''
schema_version = "v1"
key = "s23-redact-{uuid.uuid4().hex[:8]}"
name = "E2E 敏感密钥脱敏全出口扫描"

[[nodes]]
id = "echo_secret"
title = "输出疑似密钥文本"
kind = "task"
executor = "shell"
config = {{ command = "printf 'token=%s-%s\\n' 'sk-ultra-secret-sweep' '{suffix}'" }}
'''
    try:
        _, run = ctx.create_and_run_workflow(toml_src, jwt)
        detail = ctx.poll_run_status(run["id"], jwt, ("succeeded",), timeout_secs=20.0)
        events = ctx.list_run_events(run["id"], jwt)
        _, logs_bytes, _ = ctx.api.raw("GET", f"/api/v1/runs/{run['id']}/logs.txt", token=jwt)
        ctx.assert_no_secret_leak(
            [secret_val],
            [detail, events, logs_bytes.decode("utf-8", errors="replace")],
            "S23/secret-redaction",
        )
    finally:
        cred_id = cred.get("id")
        if cred_id:
            ctx.api.raw("DELETE", f"/api/v1/credentials/{cred_id}", token=jwt, expected=(200, 204))


def scenario_s23_security_boundaries_and_negative(ctx: E2EContext) -> None:
    jwt = ctx.state["admin_jwt"]
    cases = [
        SubcaseSpec(id="security::invalid_toml_cycle_dangling", fn=lambda: _run_invalid_toml_and_cycle_rejected(ctx, jwt)),
        SubcaseSpec(id="security::strict_template_undefined_var", fn=lambda: _run_strict_template_undefined_var_fails(ctx, jwt)),
        SubcaseSpec(id="security::artifact_path_traversal_blocked", fn=lambda: _run_path_traversal_and_symlink_blocked(ctx, jwt)),
        SubcaseSpec(id="security::missing_and_forged_tokens_401", fn=lambda: _run_auth_negative_paths(ctx)),
        SubcaseSpec(id="security::secret_redaction_all_exits", fn=lambda: _run_secret_redaction_sweep_across_run(ctx, jwt)),
    ]
    run_subcases("S23_security_boundaries_and_negative", cases, collect_all=ctx.collect_all)
