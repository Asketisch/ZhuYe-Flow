#!/usr/bin/env bash
set -euo pipefail

# ZhuYe-Flow 一键全链路端到端（E2E）测试脚本
# 自动串联：PostgreSQL -> 编译构建 -> 伪装 LLM HTTP 服务 -> zhuye-flow (migrate/seed/all) -> E2E 全场景验证 -> 自动清理

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT_DIR"

SKIP_BUILD=false
SKIP_WEB_BUILD=false
ISOLATED_PG=false
KEEP_ARTIFACTS=false
SPLIT_PROCS=false
SCENARIO=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --skip-build) SKIP_BUILD=true; shift ;;
    --skip-web-build) SKIP_WEB_BUILD=true; shift ;;
    --isolated-pg) ISOLATED_PG=true; shift ;;
    --keep-artifacts) KEEP_ARTIFACTS=true; shift ;;
    --split) SPLIT_PROCS=true; shift ;;
    --scenario) SCENARIO="${2:-}"; shift 2 ;;
    -h|--help)
      echo "用法: $0 [--skip-build] [--skip-web-build] [--isolated-pg] [--split] [--keep-artifacts] [--scenario <name>]"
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
mkdir -p "$WORKDIR"/{zhuye_home,cli_bin,artifacts,workspaces,logs}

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
    echo "!!! E2E 测试失败，最近日志片段如下 !!!" >&2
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
if [[ "$ISOLATED_PG" == "true" || ( -z "$DB_URL" && ! $(tcp_open 127.0.0.1 5432; echo $?) -eq 0 ) ]]; then
  # 避免 bash ! 在算术里歧义，直接显式判定：
  true
fi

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
  for _ in $(seq 1 40); do
    if docker exec "$EPHEMERAL_PG_CONTAINER" pg_isready -U zhuye_flow -d zhuye_flow >/dev/null 2>&1; then
      ready=true
      break
    fi
    sleep 0.5
  done
  if [[ "$ready" != "true" ]]; then
    echo "临时 PostgreSQL 容器启动超时。" >&2
    exit 1
  fi
  DB_URL="postgres://zhuye_flow:zhuye_flow_dev@127.0.0.1:${PG_PORT}/zhuye_flow"
fi

echo "==> [3/6] 运行 Fake LLM 单元测试并启动伪装 LLM HTTP 服务"
python3 -m unittest tests/e2e/test_fake_llm_server.py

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
FAKE_LLM_PORT="$(cat "$FAKE_LLM_PORT_FILE")"
FAKE_LLM_URL="http://127.0.0.1:${FAKE_LLM_PORT}"

for _ in $(seq 1 30); do
  if python3 -c "import urllib.request; urllib.request.urlopen('${FAKE_LLM_URL}/health', timeout=1).read()" >/dev/null 2>&1; then
    break
  fi
  sleep 0.2
done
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
if [[ "$SPLIT_PROCS" == "true" ]]; then
  "$ZHUYE_FLOW_BIN" api \
    --listen "127.0.0.1:${API_PORT}" \
    --database-url "$DB_URL" \
    --artifacts-dir "$WORKDIR/artifacts" \
    ${STATIC_ARGS[@]+"${STATIC_ARGS[@]}"} \
    > "$WORKDIR/logs/zhuye_flow.log" 2>&1 &
  FLOW_PID=$!

  "$ZHUYE_FLOW_BIN" worker \
    --database-url "$DB_URL" \
    --artifacts-dir "$WORKDIR/artifacts" \
    --workspace-dir "$WORKDIR/workspaces" \
    > "$WORKDIR/logs/zhuye_flow_worker.log" 2>&1 &
  WORKER_PID=$!
else
  "$ZHUYE_FLOW_BIN" all \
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
  echo "zhuye-flow all 启动超时。" >&2
  exit 1
fi
echo "    ZhuYe-Flow 服务就绪: ${BASE_URL}"

echo "==> [6/6] 执行全场景端到端测试套件"
SUITE_ARGS=(
  --base-url "$BASE_URL"
  --fake-llm-url "$FAKE_LLM_URL"
  --zhuye-flow-bin "$ZHUYE_FLOW_BIN"
  --database-url "$DB_URL"
  --workdir "$WORKDIR"
)
if [[ ${#STATIC_ARGS[@]} -gt 0 ]]; then
  SUITE_ARGS+=(--static-enabled)
fi
if [[ -n "$SCENARIO" ]]; then
  SUITE_ARGS+=(--scenario "$SCENARIO")
fi

python3 "$ROOT_DIR/tests/e2e/e2e_suite.py" "${SUITE_ARGS[@]}"
