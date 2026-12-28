#!/usr/bin/env bash
# ZhuYe-Flow 分层测试入口脚本
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

LAYER="${1:-all}"

run_static() {
  echo "==> [static] 格式、静态审查与分层约束校验"
  cargo fmt --all -- --check
  python3 tests/static/check_repo.py
  python3 -m unittest discover -s tests/e2e -p 'test_*.py'
}

run_backend() {
  echo "==> [backend] workspace clippy 与 Rust 单元测试"
  cargo clippy --workspace --all-targets -- -D warnings
  ZHUYE_MODEL=mock cargo test --workspace --lib
}

run_integration() {
  echo "==> [integration] PostgreSQL + Engine + API/Worker + External CLI E2E"
  ZHUYE_MODEL=mock ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1 cargo test --workspace
}

run_security() {
  echo "==> [security] 凭据加密保险箱、RBAC、出站 SSRF、产物路径与 API 越权矩阵校验"
  cargo test -p flow-domain -- rbac vault sanitize outbound security
  cargo test -p flow-storage --lib blob_store
  cargo test -p flow-nodes --lib http
  ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1 cargo test -p flow-harness --test external_harness_e2e
  cargo test -p zhuye-flow --test security_rbac_matrix_e2e
  cargo test -p zhuye-flow --test security_rbac_matrix_ext_e2e
  cargo test -p zhuye-flow --test security_rbac_matrix_roadmap_e2e
}

run_frontend() {
  echo "==> [frontend] TypeScript 类型检查与 Vitest 单测"
  if [[ ! -d web/node_modules ]]; then
    if [[ -f web/pnpm-lock.yaml ]]; then
      pnpm --dir web install --frozen-lockfile
    else
      pnpm --dir web install
    fi
  fi
  pnpm --dir web lint
  pnpm --dir web test
}

run_release() {
  echo "==> [release] Docker Compose、全套 SOP 蓝图校验与 Web 产物构建"
  docker compose -f compose.yaml config -q
  pnpm --dir web build
  cargo build -p zhuye-flow -p flow-gate-mcp
  for sop in templates/sops/*.toml; do
    cargo run -q --bin zhuye-flow -- validate "$sop" --templates-dir templates
  done
}

run_e2e() {
  echo "==> [e2e] PostgreSQL + Fake LLM HTTP 服务 + Web/API/Worker/CLI 全链路端到端测试"
  if [[ -n "${DATABASE_URL:-}" ]]; then
    ./tests/e2e/run_e2e.sh
  else
    ./tests/e2e/run_e2e.sh --isolated-pg
  fi
}

run_e2e_split() {
  echo "==> [e2e-split] 分离 api + worker 双进程全链路端到端测试"
  ./tests/e2e/run_e2e.sh --isolated-pg --split
}

run_e2e_web() {
  echo "==> [e2e-web] 后端 E2E + Playwright 真实浏览器 Web UI 端到端测试"
  ./tests/e2e/run_e2e.sh --isolated-pg --with-web-ui
}

run_e2e_faults() {
  echo "==> [e2e-faults] LLM/引擎/外部 CLI/安全 故障注入矩阵（collect-all）"
  ./tests/e2e/run_e2e.sh --isolated-pg --collect-all --tag llm-faults,resilience,security
}

run_e2e_exhaustive() {
  echo "==> [e2e-exhaustive] 全量 S1–S23 穷举 + 双进程 split + Worker 混沌 + 覆盖度矩阵"
  ./tests/e2e/run_e2e.sh --isolated-pg --split --chaos --collect-all
}

case "$LAYER" in
  static)
    run_static
    ;;
  backend)
    run_backend
    ;;
  integration)
    run_integration
    ;;
  security)
    run_security
    ;;
  frontend)
    run_frontend
    ;;
  release)
    run_release
    ;;
  e2e)
    run_e2e
    ;;
  e2e-split)
    run_e2e_split
    ;;
  e2e-web)
    run_e2e_web
    ;;
  e2e-faults)
    run_e2e_faults
    ;;
  e2e-exhaustive)
    run_e2e_exhaustive
    ;;
  all)
    run_static
    run_integration
    run_frontend
    run_release
    run_e2e
    ;;
  *)
    echo "未知测试层: $LAYER (可选: static | backend | integration | security | frontend | release | e2e | e2e-split | e2e-web | e2e-faults | e2e-exhaustive | all)" >&2
    exit 3
    ;;
esac
