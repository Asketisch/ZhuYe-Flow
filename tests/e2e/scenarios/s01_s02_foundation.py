"""S1 服务健康与前端资源托管 + S2 认证/RBAC/项目/Git 仓库与凭据初始化。"""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

from lib.context import E2EContext


def scenario_s1_health_and_web_bundle(ctx: E2EContext) -> None:
    health = ctx.api.json("GET", "/healthz")
    assert health.get("status") == "ok", health

    fake_health = ctx.mock.json("GET", "/health")
    assert fake_health.get("status") == "ok", fake_health

    openapi = ctx.api.json("GET", "/api/v1/system/openapi.json")
    assert "paths" in openapi and len(openapi["paths"]) > 10, "OpenAPI paths incomplete"

    if ctx.args.static_enabled:
        _, html_bytes, hdrs = ctx.api.raw("GET", "/", expected=200)
        html = html_bytes.decode("utf-8", errors="replace")
        assert '<div id="root"' in html or "<html" in html.lower(), "index.html invalid"
        assert "text/html" in hdrs.get("content-type", ""), hdrs
        m = re.search(r'src="(/assets/[^"]+\.js)"', html)
        assert m, f"Vite bundle script not found in index.html: {html[:500]}"
        js_path = m.group(1)
        _, js_bytes, _ = ctx.api.raw("GET", js_path, expected=200)
        assert len(js_bytes) > 1024, f"Web bundle {js_path} 体积过小"


def scenario_s2_auth_rbac_and_git_repo(ctx: E2EContext) -> None:
    admin_email = f"admin-{ctx.sfx}@example.com"
    dev_email = f"dev-{ctx.sfx}@example.com"
    outsider_email = f"outsider-{ctx.sfx}@example.com"

    reg_admin = ctx.api.json(
        "POST",
        "/api/v1/auth/register",
        {"email": admin_email, "password": "Password123!", "display_name": "E2E Admin"},
    )
    refresh_tok = reg_admin["refresh_token"]

    refreshed = ctx.api.json(
        "POST", "/api/v1/auth/refresh", {"refresh_token": refresh_tok}
    )
    assert refreshed.get("access_token"), refreshed
    admin_jwt = refreshed["access_token"]

    me = ctx.api.json("GET", "/api/v1/auth/me", token=admin_jwt)
    assert me["email"] == admin_email, me

    pat = ctx.api.json(
        "POST",
        "/api/v1/auth/api-tokens",
        {"name": f"e2e-pat-{ctx.sfx}", "scopes": ["*"]},
        token=admin_jwt,
    )
    pat_token = pat["token"]
    assert pat_token.startswith("zf_pat_"), pat
    pat_id = pat["record"]["id"]
    reveal = ctx.api.json(
        "GET", f"/api/v1/auth/api-tokens/{pat_id}/reveal", token=admin_jwt
    )
    assert reveal["token"] == pat_token

    caps = ctx.api.json("GET", "/api/v1/capabilities", token=pat_token)
    assert caps.get("service") or caps.get("capabilities") or isinstance(caps, dict)
    models_info = ctx.api.json("GET", "/api/v1/executor-models", token=pat_token)
    assert len(models_info["items"]) >= 10

    reg_dev = ctx.api.json(
        "POST",
        "/api/v1/auth/register",
        {"email": dev_email, "password": "Password123!", "display_name": "E2E Dev"},
    )
    dev_jwt = reg_dev["access_token"]
    dev_uid = reg_dev["user"]["id"]

    reg_outsider = ctx.api.json(
        "POST",
        "/api/v1/auth/register",
        {"email": outsider_email, "password": "Password123!", "display_name": "E2E Outsider"},
    )
    outsider_jwt = reg_outsider["access_token"]

    dom = ctx.api.json(
        "POST",
        "/api/v1/business-domains",
        {"slug": f"e2e-dom-{ctx.sfx}", "name": "端到端核心域"},
        token=admin_jwt,
    )
    proj = ctx.api.json(
        "POST",
        "/api/v1/projects",
        {"slug": f"e2e-proj-{ctx.sfx}", "name": f"E2E Project {ctx.sfx}"},
        token=admin_jwt,
    )
    pid = proj["id"]

    # 越权校验：非项目成员不得访问受保护项目资源
    ctx.api.raw("GET", f"/api/v1/projects/{pid}/repositories", token=outsider_jwt, expected=403)
    ctx.api.raw("GET", f"/api/v1/runs?project_id={pid}", token=outsider_jwt, expected=403)

    ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/business-domain",
        {"business_domain_id": dom["id"], "note": "e2e bind"},
        token=admin_jwt,
    )
    ctx.api.json(
        "PUT",
        f"/api/v1/projects/{pid}/members",
        {"user_id": dev_uid, "role": "maintainer"},
        token=admin_jwt,
    )

    ctx.api.json(
        "POST",
        "/api/v1/platform/hosts",
        {
            "kind": "https",
            "host": "git.internal.local",
            "port": 443,
            "fingerprint": "SHA256:e2e-mock-fp",
        },
        token=admin_jwt,
    )

    # 构造本地临时 Git 仓库并验证真实 git ls-remote 校验路径
    git_src = Path(ctx.args.workdir) / f"sample-repo-{ctx.sfx}"
    git_src.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "-b", "main"], cwd=git_src, check=True, capture_output=True)
    subprocess.run(["git", "config", "user.email", "e2e@example.com"], cwd=git_src, check=True)
    subprocess.run(["git", "config", "user.name", "E2E"], cwd=git_src, check=True)
    (git_src / "README.md").write_text("# E2E Sample Repo\n", encoding="utf-8")
    subprocess.run(["git", "add", "."], cwd=git_src, check=True)
    subprocess.run(["git", "commit", "-m", "init"], cwd=git_src, check=True, capture_output=True)

    # 安全红线：非平台管理员不得注册宿主机本地路径或 file:// 仓库
    ctx.api.raw(
        "POST",
        f"/api/v1/projects/{pid}/repositories",
        {
            "name": "blocked-local-repo",
            "repo_url": str(git_src),
            "default_branch": "main",
            "work_branch_prefix": "flow/",
        },
        token=dev_jwt,
        expected=400,
    )
    repo = ctx.api.json(
        "POST",
        f"/api/v1/projects/{pid}/repositories",
        {
            "name": "local-e2e-repo",
            "repo_url": str(git_src),
            "default_branch": "main",
            "work_branch_prefix": "flow/",
        },
        token=admin_jwt,
    )
    repo_id = repo["id"]
    verified = ctx.api.json(
        "POST", f"/api/v1/repositories/{repo_id}/verify", {}, token=dev_jwt
    )
    assert verified.get("reachable") or verified.get("ok"), verified

    # 创建项目级环境变量凭据供外部 CLI 测试节点透传 FAKE_LLM_URL
    ctx.api.json(
        "POST",
        "/api/v1/credentials",
        {
            "scope": "project_shared",
            "project_id": pid,
            "name": "FAKE_LLM_URL",
            "kind": "env_secret",
            "secret_value": ctx.args.fake_llm_url,
        },
        token=admin_jwt,
    )

    ctx.state.update(
        {
            "admin_jwt": admin_jwt,
            "dev_jwt": dev_jwt,
            "outsider_jwt": outsider_jwt,
            "pat_token": pat_token,
            "dom_id": dom["id"],
            "project_id": pid,
            "repo_id": repo_id,
            "git_src": str(git_src),
        }
    )
