# 阶段 1：构建 React 19 Web 前台静态产物
FROM node:24-bookworm-slim AS web-builder
WORKDIR /app/web
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml* ./
RUN pnpm install --frozen-lockfile || pnpm install
COPY web/ ./
RUN pnpm build

# 阶段 2：构建 Rust 统一二进制 zhuye-flow 与 MCP 门禁工具 flow-gate-mcp
FROM rust:1.89-bookworm AS rust-builder
WORKDIR /app
COPY . .
RUN cargo build --release -p zhuye-flow -p flow-gate-mcp

# 阶段 3：最小化运行时镜像
FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates git curl && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=rust-builder /app/target/release/zhuye-flow /usr/local/bin/zhuye-flow
COPY --from=rust-builder /app/target/release/flow-gate-mcp /usr/local/bin/flow-gate-mcp
COPY --from=web-builder /app/web/dist /app/web
COPY templates /app/templates
COPY migrations /app/migrations
EXPOSE 8090
CMD ["zhuye-flow", "api", "--bind", "0.0.0.0:8090", "--static-dir", "/app/web"]
