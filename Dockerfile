# 阶段 1：构建 React 19 Web 前台静态产物
FROM node:24-bookworm-slim AS web-builder
WORKDIR /app/web
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml* web/pnpm-workspace.yaml* ./
RUN pnpm install --frozen-lockfile || pnpm install
COPY web/ ./
RUN pnpm build

# 阶段 2：构建 Rust 统一二进制 zhuye-flow 与 MCP 门禁工具 flow-gate-mcp
FROM rust:1-slim-bookworm AS rust-builder
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential cmake pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY . .
RUN cargo build --release -p zhuye-flow -p flow-gate-mcp

# 阶段 3：最小化运行时镜像（内置 Docker CLI 以调度常驻/即用即销毁容器沙盒）
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates git curl && rm -rf /var/lib/apt/lists/*
COPY --from=docker:27-cli /usr/local/bin/docker /usr/local/bin/docker
WORKDIR /app
COPY --from=rust-builder /app/target/release/zhuye-flow /usr/local/bin/zhuye-flow
COPY --from=rust-builder /app/target/release/flow-gate-mcp /usr/local/bin/flow-gate-mcp
COPY --from=web-builder /app/web/dist /app/web
COPY templates /app/templates
COPY migrations /app/migrations
EXPOSE 8090
CMD ["zhuye-flow", "api", "--bind", "0.0.0.0:8090", "--static-dir", "/app/web"]
