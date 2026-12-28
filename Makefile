# ── ZhuYe-Flow Makefile ────────────────────────────────────────────────────
.PHONY: check clippy test build fmt pr main release e2e e2e-split e2e-web e2e-faults e2e-exhaustive migrate seed dev-db dev-down run-all web-install web-build gc gc-deep help

GC_DAYS ?= 7

## check: 全 workspace 编译检查
check:
	cargo check --workspace --all-targets

## clippy: 全 workspace 严格 lint 检查
clippy:
	cargo clippy --workspace --all-targets -- -D warnings

## fmt: 检查 Rust 代码格式
fmt:
	cargo fmt --all -- --check

## test: 运行全部 Rust 测试（离线 mock 模式）
test:
	ZHUYE_MODEL=mock ZHUYE_FLOW_ALLOW_HOST_UNSANDBOXED_EXEC=1 cargo test --workspace

## build: 以 release 模式编译 zhuye-flow 与 flow-gate-mcp
build:
	cargo build --release -p zhuye-flow -p flow-gate-mcp

## pr: 运行 PR 门禁套件（静态审查 + 单元 + 前端校验）
pr:
	python3 tests/runner.py run --suite pr

## main: 运行主干全量集成与安全门禁（需运行 dev-db）
main:
	python3 tests/runner.py run --suite main

## release: 运行发布验证套件
release:
	python3 tests/runner.py run --suite release

## e2e: 启动伪装 LLM HTTP 服务并运行全场景端到端测试（S1-S23）
e2e:
	./tests/e2e/run_e2e.sh --isolated-pg

## e2e-split: 双进程分离模式（api + worker）运行端到端测试
e2e-split:
	./tests/e2e/run_e2e.sh --isolated-pg --split

## e2e-faults: 专注 LLM/引擎/外部 CLI/安全 故障注入矩阵（collect-all 汇总全部问题）
e2e-faults:
	./tests/e2e/run_e2e.sh --isolated-pg --collect-all --tag llm-faults,resilience,security

## e2e-exhaustive: 全量穷举端到端测试（S1-S23 + 双进程 split + 混沌 + 覆盖度矩阵）
e2e-exhaustive:
	./tests/e2e/run_e2e.sh --isolated-pg --split --chaos --collect-all

## e2e-web: 运行后端全场景 E2E 并串联 Playwright 真实浏览器 Web UI E2E
e2e-web:
	./tests/e2e/run_e2e.sh --isolated-pg --with-web-ui

## dev-db: 启动本地开发用 PostgreSQL 17
dev-db:
	docker compose -f compose.dev.yaml up -d

## dev-down: 停止本地开发用 PostgreSQL
dev-down:
	docker compose -f compose.dev.yaml down

## migrate: 显式执行数据库迁移
migrate:
	cargo run -p zhuye-flow -- migrate

## seed: 显式导入内置 Role 与 SOP 蓝图
seed:
	cargo run -p zhuye-flow -- seed-blueprints --templates-dir templates

## run-all: 单进程启动控制面与执行面（含 Web 静态资源托管）
run-all:
	cargo run -p zhuye-flow -- all --static-dir web/dist

## web-install: 安装 Web 前台依赖
web-install:
	pnpm --dir web install

## web-build: 构建 Web 前台静态产物
web-build:
	pnpm --dir web build

## gc: 清理 target 下冗余中间缓存（适配 Cargo 1.100 v2 build-dir 布局）
gc:
	rm -rf target/*/incremental target/*/*/incremental target/debug/.fingerprint target/debug/examples target/llvm-cov-target target/tmp
	@for d in target/*/build target/*/*/build; do \
		if [ -d "$$d" ]; then \
			find "$$d" -mindepth 2 -maxdepth 2 -type d -mtime +$(GC_DAYS) -exec rm -rf {} + 2>/dev/null || true; \
			find "$$d" -mindepth 1 -maxdepth 1 -type d -exec rmdir {} + 2>/dev/null || true; \
		fi; \
	done
	@echo "✅ removed incremental/examples/llvm-cov + build units older than $(GC_DAYS)d"

## gc-deep: 深度清理全部 debug 构建缓存（配合全局 sccache 可快速回填）
gc-deep: gc
	rm -rf target/debug/build target/debug/deps target/release/build
	@echo "✅ removed target/{debug,release}/build 与 debug/deps"

## help: 打印常用开发命令
help:
	@echo "可用命令:"
	@echo "  make check       - 全 workspace 类型检查"
	@echo "  make clippy      - 全 workspace clippy 检查"
	@echo "  make test        - 运行全量 Rust 测试"
	@echo "  make pr          - 运行 PR 门禁套件"
	@echo "  make main        - 主干全量门禁"
	@echo "  make e2e         - 运行 Fake LLM 全场景端到端测试 S1-S12（自动托管隔离 PG）"
	@echo "  make e2e-split   - 双进程隔离模式（api + worker）运行端到端测试"
	@echo "  make e2e-web     - 后端全场景 E2E + Playwright 真实浏览器 Web UI E2E"
	@echo "  make release     - 运行发布门禁套件"
	@echo "  make dev-db      - 启动开发态 PostgreSQL"
	@echo "  make migrate     - 执行数据库 Schema 迁移"
	@echo "  make seed        - 导入内置 Role 与 SOP 蓝图"
	@echo "  make run-all     - 本地单进程启动 API + Worker"
	@echo "  make gc          - 清 incremental/examples 与超过 $(GC_DAYS) 天的过期构建单元"
	@echo "  make gc-deep     - 深度清理全部中间构建单元（配合 sccache 快速回填）"
