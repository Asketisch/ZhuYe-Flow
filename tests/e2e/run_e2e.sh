#!/usr/bin/env bash
set -euo pipefail

# ZhuYe-Flow 一键全链路端到端（E2E）测试脚本
# 自动串联：PostgreSQL -> 编译构建 -> 伪装 LLM HTTP 服务 -> zhuye-flow (migrate/seed/all|split)
#          -> 后端 S1-S12 全场景（或按 --scenario / --tag 筛选） -> 可选 Playwright Web UI E2E -> 报告与清理

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

SKIP_BUILD=false
SKIP_WEB_BUILD=false
ISOLATED_PG=false
KEEP_ARTIFACTS=false
SPLIT_PROCS=false
WITH_WEB_UI=false
WEB_ONLY=false
COLLECT_ALL=false
CHAOS_ENABLED=false
SKIP_COVERAGE=false
SCENARIO=""
TAG=""
REPORT_DIR=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) SKIP_BUILD=true; shift ;;
    --skip-web-build) SKIP_WEB_BUILD=true; shift ;;
    --isolated-pg) ISOLATED_PG=true; shift ;;
    --keep-artifacts) KEEP_ARTIFACTS=true; shift ;;
    --split) SPLIT_PROCS=true; shift ;;
    --chaos) CHAOS_ENABLED=true; SPLIT_PROCS=true; shift ;;
    --collect-all) COLLECT_ALL=true; shift ;;
    --skip-coverage-check) SKIP_COVERAGE=true; shift ;;
    --with-web-ui) WITH_WEB_UI=true; shift ;;
    --web-only) WEB_ONLY=true; WITH_WEB_UI=true; shift ;;
    --scenario) SCENARIO="${2:-}"; shift 2 ;;
    --tag) TAG="${2:-}"; shift 2 ;;
    --report-dir) REPORT_DIR="${2:-}"; shift 2 ;;
    -h|--help)
      cat <<'EOF'
用法: ./tests/e2e/run_e2e.sh [选项]

选项:
  --skip-build          跳过 cargo build (zhuye-flow / flow-gate-mcp)
  --skip-web-build      跳过 web 前端静态包构建
  --isolated-pg         强制使用临时 Docker PostgreSQL 17 容器（自动销毁）
  --split               分离启动独立的 zhuye-flow api 与 worker 双进程
  --chaos               启用混沌测试（隐含 --split，运行 SIGKILL/租约接管/并发场景）
  --collect-all         失败后继续跑完其余独立场景与子用例，一次汇总全部问题
  --skip-coverage-check 跳过结束后生成 coverage_matrix.md
  --scenario <names>    仅运行指定场景（支持逗号分隔，自动补齐前置依赖）
  --tag <tags>          按标签筛选场景（如 core,llm-faults,resilience,chaos,platform,security）
  --with-web-ui         后端场景通过后继续执行 Playwright Web UI E2E 子套件
  --web-only            跳过后端 Python 场景，仅运行 Playwright Web UI E2E
  --report-dir <dir>    指定报告输出目录（默认 .test-results/e2e/<RUN_ID>）
  --keep-artifacts      成功后保留工作区与产物临时目录
EOF
      exit 0
      ;;
    *)
      echo "未知参数: $1" >&2
      exit 2
      ;;
  esac
done

pick_free_port() {
  python3 -c '
import socket
with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
    s.bind(("127.0.0.1", 0))
    print(s.getsockname()[1])
'
}

tcp_open() {
  python3 - "$1" "$2" <<'PY'
import socket, sys
host, port = sys.argv[1], int(sys.argv[2])
try:
    with socket.create_connection((host, port), timeout=1.0):
        sys.exit(0)
except OSError:
    sys.exit(1)
PY
}

RUN_ID="$(date +%Y%m%d-%H%M%S)-$$"
WORKDIR="$ROOT_DIR/.test-results/e2e/$RUN_ID"
if [[ -z "$REPORT_DIR" ]]; then
  REPORT_DIR="$WORKDIR"
fi
mkdir -p "$WORKDIR"/{zhuye_home,cli_bin,artifacts,workspaces,logs}
mkdir -p "$REPORT_DIR"

EPHEMERAL_PG_CONTAINER=""
FAKE_LLM_PID=""
FLOW_PID=""
WORKER_PID=""
EXIT_CODE=0

cleanup() {
  local rc=$?
  set +e
  if [[ $rc -ne 0 ]]; then
    EXIT_CODE=$rc
    echo ""
    echo "!!! E2E 测试失败（exit=${rc}），现场目录: $WORKDIR !!!" >&2
    if [[ -f "$REPORT_DIR/summary.md" ]]; then
      echo "--- $REPORT_DIR/summary.md ---" >&2
      cat "$REPORT_DIR/summary.md" >&2
    fi
    if [[ -d "$REPORT_DIR/diagnostics" ]]; then
      echo "--- 诊断文件目录: $REPORT_DIR/diagnostics ---" >&2
      ls -la "$REPORT_DIR/diagnostics" >&2
    fi
    if [[ -f "$WORKDIR/logs/fake_llm.log" ]]; then
      echo "--- tail $WORKDIR/logs/fake_llm.log ---" >&2
      tail -n 40 "$WORKDIR/logs/fake_llm.log" >&2
    fi
    if [[ -f "$WORKDIR/logs/zhuye_flow.log" ]]; then
      echo "--- tail $WORKDIR/logs/zhuye_flow.log ---" >&2
      tail -n 60 "$WORKDIR/logs/zhuye_flow.log" >&2
    fi
    if [[ -f "$WORKDIR/logs/zhuye_flow_worker.log" ]]; then
      echo "--- tail $WORKDIR/logs/zhuye_flow_worker.log ---" >&2
      tail -n 60 "$WORKDIR/logs/zhuye_flow_worker.log" >&2
    fi
  fi
  if [[ -n "$WORKER_PID" ]] && kill -0 "$WORKER_PID" 2>/dev/null; then
    kill "$WORKER_PID" 2>/dev/null || true
    wait "$WORKER_PID" 2>/dev/null || true
  fi
  if [[ -n "$FLOW_PID" ]] && kill -0 "$FLOW_PID" 2>/dev/null; then
    kill "$FLOW_PID" 2>/dev/null || true
    wait "$FLOW_PID" 2>/dev/null || true
  fi
  if [[ -n "$FAKE_LLM_PID" ]] && kill -0 "$FAKE_LLM_PID" 2>/dev/null; then
    kill "$FAKE_LLM_PID" 2>/dev/null || true
    wait "$FAKE_LLM_PID" 2>/dev/null || true
  fi
  if [[ -n "$EPHEMERAL_PG_CONTAINER" ]]; then
    docker rm -f "$EPHEMERAL_PG_CONTAINER" >/dev/null 2>&1 || true
  fi
  if [[ "$KEEP_ARTIFACTS" != "true" && $EXIT_CODE -eq 0 ]]; then
    rm -rf "$WORKDIR/artifacts" "$WORKDIR/workspaces" "$WORKDIR/cli_artifacts" "$WORKDIR/cli_workspaces"
  fi
  exit "$EXIT_CODE"
}
trap cleanup EXIT

echo "==> [1/6] 检查并准备构建产物与伪装 CLI 包装"
if [[ "$SKIP_BUILD" != "true" ]]; then
  cargo build --bin zhuye-flow --bin flow-gate-mcp
fi

ZHUYE_FLOW_BIN="$ROOT_DIR/target/debug/zhuye-flow"
GATE_MCP_BIN="$ROOT_DIR/target/debug/flow-gate-mcp"
if [[ ! -x "$ZHUYE_FLOW_BIN" || ! -x "$GATE_MCP_BIN" ]]; then
  echo "缺少二进制文件：$ZHUYE_FLOW_BIN 或 $GATE_MCP_BIN（可去掉 --skip-build 后重试）" >&2
  exit 1
fi

STATIC_ARGS=()
if [[ "$SKIP_WEB_BUILD" != "true" && -f "$ROOT_DIR/web/package.json" ]]; then
  pnpm --dir "$ROOT_DIR/web" build
fi
if [[ -f "$ROOT_DIR/web/dist/index.html" ]]; then
  STATIC_ARGS=(--static-dir "$ROOT_DIR/web/dist")
fi
if [[ "$WITH_WEB_UI" == "true" && ${#STATIC_ARGS[@]} -eq 0 ]]; then
  echo "启用了 --with-web-ui / --web-only，但未找到 web/dist/index.html（请去掉 --skip-web-build 或先执行 make web-build）" >&2
  exit 1
fi

# 准备伪装外部 CLI 执行器（供 ExternalCliHarness 与 Runner 探针调用）
ln -sf "$GATE_MCP_BIN" "$WORKDIR/cli_bin/flow-gate-mcp"
cat > "$WORKDIR/cli_bin/claude" <<SH
#!/usr/bin/env bash
exec python3 "$ROOT_DIR/tests/e2e/fake_external_cli.py" "\$@"
SH
cat > "$WORKDIR/cli_bin/codex" <<SH
#!/usr/bin/env bash
exec python3 "$ROOT_DIR/tests/e2e/fake_external_cli.py" "\$@"
SH
chmod +x "$WORKDIR/cli_bin/claude" "$WORKDIR/cli_bin/codex"

echo "==> [2/6] 准备 PostgreSQL 数据库连接"
DB_URL="${DATABASE_URL:-}"
if [[ "$ISOLATED_PG" != "true" && -z "$DB_URL" ]]; then
  if tcp_open 127.0.0.1 5432; then
    DB_URL="postgres://zhuye_flow:zhuye_flow_dev@127.0.0.1:5432/zhuye_flow"
    echo "    复用本地 PostgreSQL (127.0.0.1:5432)"
  fi
fi

if [[ -z "$DB_URL" ]]; then
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    echo "PostgreSQL 不可达且 Docker 守护进程未运行，无法自动拉起测试库。" >&2
    exit 1
  fi
  PG_PORT="$(pick_free_port)"
  EPHEMERAL_PG_CONTAINER="zhuye-flow-e2e-pg-${RUN_ID}"
  echo "    启动临时 Docker PostgreSQL (port=${PG_PORT}, container=${EPHEMERAL_PG_CONTAINER})"
  docker run -d --name "$EPHEMERAL_PG_CONTAINER" \
    -e POSTGRES_USER=zhuye_flow \
    -e POSTGRES_PASSWORD=zhuye_flow_dev \
    -e POSTGRES_DB=zhuye_flow \
    -p "127.0.0.1:${PG_PORT}:5432" \
    postgres:17-alpine >/dev/null

  ready=false
  for _ in $(seq 1 60); do
    if docker exec "$EPHEMERAL_PG_CONTAINER" pg_isready -U zhuye_flow -d zhuye_flow >/dev/null 2>&1; then
      ready=true
      break
    fi
    sleep 0.5
  done
  if [[ "$ready" != "true" ]]; then
    echo "临时 PostgreSQL 容器启动超时（container=${EPHEMERAL_PG_CONTAINER}）。" >&2
    docker logs --tail 30 "$EPHEMERAL_PG_CONTAINER" >&2 || true
    exit 1
  fi
  DB_URL="postgres://zhuye_flow:zhuye_flow_dev@127.0.0.1:${PG_PORT}/zhuye_flow"
fi

echo "==> [3/6] 运行 E2E 基座单元测试并启动伪装 LLM HTTP 服务"
python3 -m unittest discover -s tests/e2e -p 'test_*.py'

FAKE_LLM_PORT_FILE="$WORKDIR/fake_llm.port"
python3 "$ROOT_DIR/tests/e2e/fake_llm_server.py" \
  --host 127.0.0.1 \
  --port 0 \
  --port-file "$FAKE_LLM_PORT_FILE" \
  --verbose \
  > "$WORKDIR/logs/fake_llm.log" 2>&1 &
FAKE_LLM_PID=$!

for _ in $(seq 1 30); do
  if [[ -s "$FAKE_LLM_PORT_FILE" ]]; then
    break
  fi
  sleep 0.2
done
if [[ ! -s "$FAKE_LLM_PORT_FILE" ]]; then
  echo "Fake LLM 未写入端口文件，启动失败。" >&2
  exit 1
fi
FAKE_LLM_PORT="$(cat "$FAKE_LLM_PORT_FILE")"
FAKE_LLM_URL="http://127.0.0.1:${FAKE_LLM_PORT}"

fake_ready=false
for _ in $(seq 1 30); do
  if python3 -c "import urllib.request; urllib.request.urlopen('${FAKE_LLM_URL}/health', timeout=1).read()" >/dev/null 2>&1; then
    fake_ready=true
    break
  fi
  sleep 0.2
done
if [[ "$fake_ready" != "true" ]]; then
  echo "Fake LLM 健康检查超时: ${FAKE_LLM_URL}" >&2
  exit 1
fi
echo "    Fake LLM 就绪: ${FAKE_LLM_URL}"

# 生成隔离 ZHUYE_HOME/config.toml 并覆盖环境变量，确保禁用 ZHUYE_MODEL=mock
cat > "$WORKDIR/zhuye_home/config.toml" <<TOML
version = 2

[active]
group = "openai"

[[model_group]]
id = "openai"
endpoint = "openai"
api_key = "sk-fake-e2e"
base_url = "${FAKE_LLM_URL}/v1"
model = "fake-gpt-4o"

[[model_group]]
id = "anthropic"
endpoint = "anthropic"
api_key = "sk-ant-fake-e2e"
base_url = "${FAKE_LLM_URL}/v1"
model = "fake-claude"

[[model_group]]
id = "google"
endpoint = "google"
api_key = "AIza-fake-e2e"
base_url = "${FAKE_LLM_URL}"
model = "fake-gemini"

[[model_group]]
id = "ollama"
endpoint = "ollama"
base_url = "${FAKE_LLM_URL}"
model = "fake-ollama"
TOML

unset ZHUYE_MODEL ZHUYE_PROVIDER
export ZHUYE_HOME="$WORKDIR/zhuye_home"
export OPENAI_API_KEY="sk-fake-e2e"
export OPENAI_BASE_URL="${FAKE_LLM_URL}/v1"
export ANTHROPIC_API_KEY="sk-ant-fake-e2e"
export ANTHROPIC_BASE_URL="${FAKE_LLM_URL}/v1"
export GEMINI_API_KEY="AIza-fake-e2e"
export GEMINI_BASE_URL="${FAKE_LLM_URL}"
export OLLAMA_HOST="${FAKE_LLM_URL}"
export ZHUYE_FLOW_CLI_BIN_CLAUDE_CODE="$WORKDIR/cli_bin/claude"
export ZHUYE_FLOW_CLI_BIN_CODEX="$WORKDIR/cli_bin/codex"
export ZHUYE_FLOW_GATE_MCP_BIN="$GATE_MCP_BIN"
export PATH="$WORKDIR/cli_bin:$PATH"

echo "==> [4/6] 执行显式数据库迁移与内置 SOP 蓝图导入"
"$ZHUYE_FLOW_BIN" migrate --database-url "$DB_URL" --artifacts-dir "$WORKDIR/artifacts"
"$ZHUYE_FLOW_BIN" seed-blueprints --database-url "$DB_URL" --artifacts-dir "$WORKDIR/artifacts" --templates-dir "$ROOT_DIR/templates"

echo "==> [5/6] 启动 zhuye-flow 服务 (split=${SPLIT_PROCS})"
API_PORT="$(pick_free_port)"
BASE_URL="http://127.0.0.1:${API_PORT}"
export ZHUYE_FLOW_DEV_MODE=true
export ZHUYE_FLOW_ALLOW_SIGNUP=true
export ZHUYE_FLOW_ALLOW_PRIVATE_HTTP=true
# 离线 E2E 需直连宿主机 Fake LLM 与包装的伪装外部 CLI，显式指定默认驱动为 passthrough（生产代码保持 fail-closed）。
export ZHUYE_FLOW_DEFAULT_SANDBOX_DRIVER="${ZHUYE_FLOW_DEFAULT_SANDBOX_DRIVER:-passthrough}"
if [[ "$SPLIT_PROCS" == "true" ]]; then
  "$ZHUYE_FLOW_BIN" api \
    --dev \
    --listen "127.0.0.1:${API_PORT}" \
    --database-url "$DB_URL" \
    --artifacts-dir "$WORKDIR/artifacts" \
    ${STATIC_ARGS[@]+"${STATIC_ARGS[@]}"} \
    > "$WORKDIR/logs/zhuye_flow.log" 2>&1 &
  FLOW_PID=$!

  "$ZHUYE_FLOW_BIN" worker \
    --dev \
    --database-url "$DB_URL" \
    --artifacts-dir "$WORKDIR/artifacts" \
    --workspace-dir "$WORKDIR/workspaces" \
    > "$WORKDIR/logs/zhuye_flow_worker.log" 2>&1 &
  WORKER_PID=$!
else
  "$ZHUYE_FLOW_BIN" all \
    --dev \
    --listen "127.0.0.1:${API_PORT}" \
    --database-url "$DB_URL" \
    --artifacts-dir "$WORKDIR/artifacts" \
    --workspace-dir "$WORKDIR/workspaces" \
    ${STATIC_ARGS[@]+"${STATIC_ARGS[@]}"} \
    > "$WORKDIR/logs/zhuye_flow.log" 2>&1 &
  FLOW_PID=$!
fi

api_ready=false
for _ in $(seq 1 60); do
  if python3 -c "import urllib.request; urllib.request.urlopen('${BASE_URL}/healthz', timeout=1).read()" >/dev/null 2>&1; then
    api_ready=true
    break
  fi
  sleep 0.25
done
if [[ "$api_ready" != "true" ]]; then
  echo "zhuye-flow 服务启动超时 (split=${SPLIT_PROCS})。" >&2
  exit 1
fi
echo "    ZhuYe-Flow 服务就绪: ${BASE_URL}"

if [[ "$WEB_ONLY" != "true" ]]; then
  echo "==> [6/6] 执行后端全场景端到端测试套件"
  SUITE_ARGS=(
    --base-url "$BASE_URL"
    --fake-llm-url "$FAKE_LLM_URL"
    --zhuye-flow-bin "$ZHUYE_FLOW_BIN"
    --database-url "$DB_URL"
    --workdir "$WORKDIR"
    --report-dir "$REPORT_DIR"
  )
  if [[ ${#STATIC_ARGS[@]} -gt 0 ]]; then
    SUITE_ARGS+=(--static-enabled)
  fi
  if [[ "$COLLECT_ALL" == "true" ]]; then
    SUITE_ARGS+=(--collect-all)
  fi
  if [[ "$CHAOS_ENABLED" == "true" ]]; then
    SUITE_ARGS+=(--chaos-enabled)
  fi
  if [[ -n "$SCENARIO" ]]; then
    SUITE_ARGS+=(--scenario "$SCENARIO")
  fi
  if [[ -n "$TAG" ]]; then
    SUITE_ARGS+=(--tag "$TAG")
  fi
  python3 "$ROOT_DIR/tests/e2e/e2e_suite.py" "${SUITE_ARGS[@]}"
else
  echo "==> [6/6] 跳过后端 Python 场景（--web-only），仅运行 Playwright Web UI E2E"
fi

if [[ "$SKIP_COVERAGE" != "true" && -f "$ROOT_DIR/tests/e2e/check_e2e_coverage.py" ]]; then
  python3 "$ROOT_DIR/tests/e2e/check_e2e_coverage.py" --report-dir "$REPORT_DIR" || true
fi

if [[ "$WITH_WEB_UI" == "true" ]]; then
  WEB_E2E_DIR="$ROOT_DIR/tests/e2e/web"
  if [[ ! -d "$WEB_E2E_DIR/node_modules" ]]; then
    echo "    安装 Playwright Web E2E 独立依赖..."
    pnpm --dir "$WEB_E2E_DIR" install
  fi
  echo "==> [Web UI] 执行 Playwright 真实浏览器端到端套件"
  E2E_BASE_URL="$BASE_URL" \
  E2E_FAKE_LLM_URL="$FAKE_LLM_URL" \
  E2E_REPORT_DIR="$REPORT_DIR" \
  pnpm --dir "$WEB_E2E_DIR" exec playwright test
fi
