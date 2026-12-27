#!/usr/bin/env bash
# ZhuYe-Flow 容器化一键部署脚本：支持构建、启动、停止、状态查看与日志追踪。
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

COMPOSE_FILE="${COMPOSE_FILE:-compose.yaml}"
ENV_FILE="${ENV_FILE:-.env}"

log() {
  printf '[deploy] %s\n' "$*"
}

fail() {
  printf '[deploy] 错误: %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
用法: ./deploy.sh <命令> [选项]

常用命令:
  build [--no-cache]      一键构建 ZhuYe-Flow 生产镜像（含 Web 前台与后端二进制）
  start [--build]         一键启动全部服务（若缺镜像则自动构建，并执行显式 DB 迁移与蓝图导入）
  up [--build]            同 start
  stop [--clean | -v]     一键停止并移除服务容器（默认保留持久化卷；加 --clean 同时删除卷与本地镜像）
  down [--clean | -v]     同 stop
  restart [--build]       重启整套服务并检查健康状态
  status                  查看容器运行状态与 /healthz 探活结果
  logs [服务名...]         追踪容器实时日志（默认全部，可传 api / worker / postgres）
  migrate                 仅在运行中的栈上显式执行数据库 Schema 迁移
  seed                    仅显式导入内置 Role 与通用 SOP 蓝图
  help                    显示本帮助信息
EOF
}

require_docker() {
  command -v docker >/dev/null 2>&1 || fail "未检测到 docker 命令，请先安装 Docker Desktop 或 Docker Engine。"
  docker compose version >/dev/null 2>&1 || fail "当前 docker 不支持 compose v2 插件，请升级 Docker。"
  docker info >/dev/null 2>&1 || fail "Docker 守护进程未运行，请先启动 Docker。"
}

compose() {
  docker compose -f "$COMPOSE_FILE" "$@"
}

validate_env_secrets() {
  local key val
  for key in POSTGRES_PASSWORD ZHUYE_FLOW_MASTER_KEY ZHUYE_FLOW_JWT_SECRET; do
    val="$(read_env_var "$key" "")"
    if [[ -z "$val" ]] || ((${#val} < 16)) || [[ "$val" == *change_me* ]] || [[ "$val" == *change-me* ]] || [[ "$val" == replace_with_* ]] || [[ "$val" == "dev-jwt-secret" ]] || [[ "$val" == "dev-master-key" ]] || [[ "$val" == "zhuye_flow_dev" ]]; then
      fail "${ENV_FILE} 中的 ${key} 尚未替换为至少 16 字节的强随机值，已拒绝继续启动。"
    fi
  done
}

ensure_env_file() {
  if [[ -f "$ENV_FILE" ]]; then
    chmod 600 "$ENV_FILE" 2>/dev/null || true
    validate_env_secrets
    return 0
  fi
  if [[ -f .env.example ]]; then
    cp .env.example "$ENV_FILE"
    chmod 600 "$ENV_FILE" 2>/dev/null || true
    if command -v openssl >/dev/null 2>&1; then
      local pg_pass master_key jwt_secret
      pg_pass="$(openssl rand -hex 24)"
      master_key="$(openssl rand -hex 32)"
      jwt_secret="$(openssl rand -hex 32)"
      python3 -c '
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
txt = txt.replace("change_me_postgres_password", sys.argv[2])
txt = txt.replace("replace_with_32_byte_hex_or_base64_master_key", sys.argv[3])
txt = txt.replace("replace_with_random_jwt_signing_secret", sys.argv[4])
p.write_text(txt, encoding="utf-8")
' "$ENV_FILE" "$pg_pass" "$master_key" "$jwt_secret"
    else
      fail "未检测到 openssl，请手动创建 ${ENV_FILE} 并填入强随机 POSTGRES_PASSWORD、ZHUYE_FLOW_MASTER_KEY 与 ZHUYE_FLOW_JWT_SECRET。"
    fi
    validate_env_secrets
    log "已基于 .env.example 生成 ${ENV_FILE}（权限 0600）并填入随机数据库口令与安全密钥。"
  else
    fail "未找到 ${ENV_FILE} 与 .env.example，拒绝使用默认弱密钥启动。"
  fi
}

read_env_var() {
  local key="$1"
  local fallback="$2"
  local val=""
  if [[ -n "${!key:-}" ]]; then
    printf '%s' "${!key}"
    return 0
  fi
  if [[ -f "$ENV_FILE" ]]; then
    val="$(grep -E "^${key}=" "$ENV_FILE" | tail -n 1 | cut -d '=' -f 2- || true)"
    val="${val%$'\r'}"
    val="${val%\"}"
    val="${val#\"}"
    val="${val%\'}"
    val="${val#\'}"
  fi
  printf '%s' "${val:-$fallback}"
}

get_image_name() {
  read_env_var "ZHUYE_FLOW_API_IMAGE" "zhuye-flow-api:latest"
}

get_worker_image_name() {
  read_env_var "ZHUYE_FLOW_WORKER_IMAGE" "zhuye-flow-worker:latest"
}

get_sandbox_image_name() {
  read_env_var "ZHUYE_FLOW_SANDBOX_IMAGE" "zhuye-flow-sandbox:latest"
}

cmd_build() {
  local extra_args=()
  for arg in "$@"; do
    case "$arg" in
      --no-cache|--pull) extra_args+=("$arg") ;;
      *) fail "build 不支持的选项: $arg" ;;
    esac
  done
  ensure_env_file
  local api_image worker_image sbx_image
  api_image="$(get_image_name)"
  worker_image="$(get_worker_image_name)"
  sbx_image="$(get_sandbox_image_name)"
  log "开始构建控制面 ${api_image}、执行面 ${worker_image} 与沙盒镜像 ${sbx_image} ..."
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    compose build "${extra_args[@]}" api worker
    compose --profile sandbox-build build "${extra_args[@]}" sandbox
  else
    compose build api worker
    compose --profile sandbox-build build sandbox
  fi
  log "镜像构建完成: ${api_image}, ${worker_image}, ${sbx_image}"
}

wait_for_api_health() {
  local port="$1"
  local url="http://127.0.0.1:${port}/readyz"
  local i
  for i in $(seq 1 45); do
    if command -v curl >/dev/null 2>&1; then
      if curl -fsS "$url" >/dev/null 2>&1; then
        return 0
      fi
    elif compose exec -T api curl -fsS "http://127.0.0.1:8090/readyz" >/dev/null 2>&1; then
      return 0
    fi
    sleep 1
  done
  return 1
}

cmd_start() {
  local force_build=0
  for arg in "$@"; do
    case "$arg" in
      --build|-b) force_build=1 ;;
      *) fail "start 不支持的选项: $arg" ;;
    esac
  done

  ensure_env_file
  local api_image worker_image sbx_image
  api_image="$(get_image_name)"
  worker_image="$(get_worker_image_name)"
  sbx_image="$(get_sandbox_image_name)"

  if [[ "$force_build" -eq 1 ]] || ! docker image inspect "$api_image" >/dev/null 2>&1 || ! docker image inspect "$worker_image" >/dev/null 2>&1 || ! docker image inspect "$sbx_image" >/dev/null 2>&1; then
    cmd_build
  fi

  log "启动 PostgreSQL 17 并等待健康检查通过..."
  compose up -d --wait postgres

  log "执行显式数据库 Schema 迁移与通用 SOP 蓝图导入..."
  compose run --rm --no-deps migrate
  compose run --rm --no-deps api zhuye-flow seed-blueprints --templates-dir /app/templates

  log "启动控制面 api 与执行面 worker ..."
  compose up -d api worker

  local port
  port="$(read_env_var "ZHUYE_FLOW_PORT" "8090")"
  if wait_for_api_health "$port"; then
    log "启动成功！Web Studio 与 API 地址: http://localhost:${port}"
    compose ps
  else
    compose ps
    fail "控制面未在预期时间内通过 /readyz 探测，可使用 './deploy.sh logs api' 排查。"
  fi
}

cmd_stop() {
  local clean=0
  for arg in "$@"; do
    case "$arg" in
      --clean|-v|--volumes) clean=1 ;;
      *) fail "stop 不支持的选项: $arg" ;;
    esac
  done

  if [[ "$clean" -eq 1 ]]; then
    log "停止服务并清理关联数据卷与本地构建镜像..."
    compose down -v --remove-orphans --rmi local
  else
    log "停止并移除服务容器（保留 pg_data / artifact_data / worker_workspaces 卷）..."
    compose down --remove-orphans
  fi
  log "已停止 ZhuYe-Flow 服务。"
}

cmd_status() {
  compose ps
  local port image_name
  port="$(read_env_var "ZHUYE_FLOW_PORT" "8090")"
  image_name="$(get_image_name)"
  if docker image inspect "$image_name" >/dev/null 2>&1; then
    log "本地镜像就绪: $image_name"
  else
    log "本地镜像尚未构建: $image_name"
  fi
  if command -v curl >/dev/null 2>&1 && curl -fsS "http://127.0.0.1:${port}/healthz" >/dev/null 2>&1; then
    log "健康检查通过: http://127.0.0.1:${port}/healthz"
  else
    log "控制面当前未响应: http://127.0.0.1:${port}/healthz"
  fi
}

cmd_logs() {
  compose logs -f --tail=100 "$@"
}

main() {
  local subcmd="${1:-help}"
  if (($# > 0)); then
    shift
  fi

  case "$subcmd" in
    help|-h|--help)
      usage
      return 0
      ;;
  esac

  require_docker

  case "$subcmd" in
    build) cmd_build "$@" ;;
    start|up) cmd_start "$@" ;;
    stop|down) cmd_stop "$@" ;;
    restart)
      cmd_stop
      cmd_start "$@"
      ;;
    status|ps) cmd_status ;;
    logs) cmd_logs "$@" ;;
    migrate)
      ensure_env_file
      compose up -d --wait postgres
      compose run --rm --no-deps api zhuye-flow migrate
      ;;
    seed)
      ensure_env_file
      compose up -d --wait postgres
      compose run --rm --no-deps api zhuye-flow seed-blueprints --templates-dir /app/templates
      ;;
    *)
      usage >&2
      fail "未知命令: $subcmd"
      ;;
  esac
}

main "$@"
