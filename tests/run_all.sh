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
}

run_backend() {
  echo "==> [backend] workspace clippy 与 Rust 单元测试"
  cargo clippy --workspace --all-targets
  ZHUYE_MODEL=mock cargo test --workspace --lib
}

run_integration() {
  echo "==> [integration] PostgreSQL + Engine + API/Worker + External CLI E2E"
  ZHUYE_MODEL=mock cargo test --workspace
}

run_security() {
  echo "==> [security] 凭据加密保险箱、RBAC 与外部 CLI 沙箱环境隔离校验"
  cargo test -p flow-domain -- rbac vault sanitize
  cargo test -p flow-harness --test external_harness_e2e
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
  all)
    run_static
    run_integration
    run_frontend
    run_release
    ;;
  *)
    echo "未知测试层: $LAYER (可选: static | backend | integration | security | frontend | release | all)" >&2
    exit 3
    ;;
esac
