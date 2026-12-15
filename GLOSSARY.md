# ZhuYe-Flow 领域词汇表

本表给出平台领域概念的**唯一命名**。架构审查与代码命名应直接使用这些词；
深化某概念后，新 module 在此登记（由 improve-codebase-architecture 流程维护）。

## 领域概念

| 术语 | 含义 | 代码落点 |
|---|---|---|
| **Run 启动**（Launch） | 「冻结快照 → 预检 → 分支校验 → 落库 → 广播 → 审计」的完整启动语义；全平台唯一实现，五种触发口（HTTP / 命名端点 / webhook / 定时 / 子流）共用 | `flow-storage::run_launch::launch_run` |
| **运行端点**（Run Endpoint） | 已发布工作流的稳定命名触发地址（`POST /api/v1/run/{endpoint_name}`），外部系统按名触发、调用者身份执行 | `workflows.endpoint_name` 列 + `routes/run_endpoint.rs` |
| **执行器目录**（Harness Catalog） | 平台支持的执行器清单单一事实源；注册中心与目录以单元测试锁定一致 | `flow-protocol::SUPPORTED_HARNESSES` |
| **事件回放泵**（Event Pump） | SSE/WS 事件流共享的「存量回放 → NOTIFY 增量 → 游标 → 终态检测」实现；传输层各自包装 | `routes/run_events_pump.rs::RunEventPump` |
| **extends 链推进器**（Chain Resolver） | 工作流继承链的解析/环检测/逐层合并唯一实现；调用方以「推进 + 按需补父蓝图」驱动 | `flow-domain::ChainResolver` |
| **产物存储接缝**（Blob Store Seam） | 产物字节存取的统一接口；URI scheme（`local://` 等）属于接口契约 | `flow-storage::ArtifactBlobStore` |
| **沙箱驱动收口点** | 新增沙箱驱动只需改动的两处分派：命令构建与容器运行时保障 | `flow-nodes::ActiveSandbox::build_exec_command`、`flow-engine::sandbox_driver::ensure_driver_runtime` |
| **费率卡**（Model Pricing） | 按 `(provider, model)` 的每百万 Token 公价；成本核算口径为「上报金额优先，费率卡公价回退，未命中仅计数」 | `model_pricing` 表 + `flow-domain::pricing` |
| **用量切片**（Usage Slice） | 按 `(provider, model)` 归组后的 Token 用量；JSON 键名解析唯一入口 | `flow-domain::pricing::UsageSlice::from_json` |
| **命名冲突基线**（Staleness Baseline） | 工作流并发编辑乐观锁：保存请求携带基线 `updated_at`，落后即 409 | `SaveWorkflowReq.expected_updated_at` |
