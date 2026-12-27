# web AGENTS.md

> **何时读我**：新增/修改页面、组件、API 客户端、i18n 文案或画布↔TOML 编解码时，读本篇。

## 定位与命令

React 19 + TypeScript + Vite + React Flow（`@xyflow/react`）。命令（在 `web/` 下执行，包管理器固定 `pnpm@12.21.0`）：

```bash
pnpm dev        # 本地开发（vite）
pnpm build      # tsc -b && vite build
pnpm lint       # tsc --noEmit 类型检查
pnpm test       # vitest run
```

根篇 `make pr` 的前端任务等价于上述 `lint + test`；改本目录后至少跑这两个。

## API 客户端分层

- **`src/api/client.ts` 提供基座 `apiFetch` / `fetchSseStream` 与核心 API；`src/api/clientExt.ts` 与 `src/api/clientRoadmap.ts` 承载平台扩展与路线图 API 并复用 `apiFetch`；`src/api/projectEvents.ts` 承载项目级 SSE 实时订阅**。新增平台接口一律加在 Ext / Roadmap 层，勿把 `client.ts` 无限撑大。
- 类型定义镜像同一分层：`src/types/flow.ts`（核心）、`src/types/flowExt.ts`（扩展）与 `src/types/flowRoadmap.ts`（路线图），且须与 `flow-protocol` 响应契约同轮同步。

## i18n 契约

**全部界面文案进 `src/i18n/translations.ts` 的 `DICTS` 双语字典（`zh` / `en`）**，经 `Locale` 类型取用；新增文案必须中英同轮补齐，禁止组件内硬编码长文案。

## 导航

| 分组 | 位置 |
|---|---|
| 核心页面 | `pages/AuthPage` `DashboardPage` `ProjectsPage` `StudioPage` `RunInspectorPage` `CatalogVaultPage` |
| 平台页面 | `pages/WorkbenchPage` `OpsCenterPage` `SandboxesPage` `IssuesPage` `ApprovalsPage` `MarketsKnowledgePage` `AccountGovernancePage` |
| 画布与编排 | `studio/graphCodec.ts`（画布 ↔ TOML 编解码）、`components/FlowCanvas.tsx` |
| 通用组件 | `components/`（`CommandPalette` `WorkflowInspectorDrawer` `WorkspacePane` `ToolHubPanel` `ToolForgeModal` `ui/Icons` `ui/ToastProvider` `ui/RichMarkdown` `ui/DiffViewer` 等）、`utils/hashRoute.ts` |

## 禁止事项

1. 不绕过 `apiFetch` 直接 `fetch`。
2. 不在组件内维护第二份后端类型——以 `src/types/` 为准向 `flow-protocol` 对齐。

## 深入阅读

- [docs/architecture.md](../docs/architecture.md)
