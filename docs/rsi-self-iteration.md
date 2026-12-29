# 基于 RSI（递归自我改进）的 ZhuYe-Family 全栈自迭代架构规划

<p align="center">
  <b>中文</b> · <a href="rsi-self-iteration.en.md">English</a>
</p>

> **文档定位与实施边界声明**：本文档是 `ZhuYe-Flow` 与上游纯框架层 `ZhuYe` 基于 **RSI（Recursive Self-Improvement，递归自我改进）** 实现安全、可验证、可回滚自迭代的**顶层架构设计蓝图**。本文档先行定稿审阅，**当前阶段不包含任何 RSI 自动改写业务代码实现**；未来立项须按本文第 6 节的 Phase 0–4 门禁逐级解锁。

---

## 1. 核心目标与第一性原理

在 AI Agent 工程化落地中，大多数所谓“自我进化”系统容易陷入两类陷阱：
- **自夸式伪进化（Goodhart / Self-Grading Drift）**：Agent 自己生成补丁、自己打分、自己放行，导致 Prompt 或工具越改越迎合自评标准，真实任务完成率反而退化；
- **边界失控（Unbounded Self-Modification）**：自改写权限触及评测基准、权限校验、沙箱隔离或审批门禁，引发不可逆的安全降级或级联故障。

因此，`ZhuYe-Flow` 与 `ZhuYe` 的 RSI 体系确立四条**不可动摇的第一性原理**：
1. **确定性优先，LLM 裁判为辅（Assertions-First）**：所有候选进化补丁必须先通过离线确定性单测、回归套件、静态架构守卫与契约校验；确定性检查未通过时直接拒绝，严禁仅凭主观打分晋升。
2. **评测锚点物理冻结（Immutable Anchored Benchmarks）**：衡量进化的黄金基准集与高危安全红线处于冻结态，任何 RSI 提案不得修改锚点测试集或评测公式。
3. **验证与执行隔离（Isolated Shadow & Canary Verification）**：一切进化提案先在隔离工作区与轻量快照沙箱中通过真实历史分叉回放（Real Fork/Shadow Replay），再经小比例灰度验证统计显著性，禁止未经验证直接全量覆盖线上资产。
4. **可逆性与渐进授权（Reversible & Tiered Autonomy）**：按影响半径分为 **L0 观测基准 → L1 平台运行资产 → L2 工作流拓扑与运行时 → L3 跨仓代码库自举** 四级，每级具备独立审批策略、熔断器与一键原子回滚能力。

---

## 2. 现有代码基线盘点与真实缺口审计

在规划 RSI 演进前，先如实审计 `ZhuYe-Flow` 与上游 `ZhuYe` 当前已沉淀的资产及尚未闭合的真实缺口：

### 2.1 `ZhuYe-Flow` 现有骨架与缺口

| 模块 / 表结构 | 当前已具备能力 | 真实缺口（尚不能称为闭环 RSI） |
|---|---|---|
| `run_evaluations`（`flow-domain/src/run_eval.rs`、`flow-worker/src/post_run.rs`） | Run 终态自动执行六维度确定性打分（控制、时延、工具、Token、恢复、交付）并输出 A/B/C/D 评级与建议 | 仅有启发式单次指标汇总，缺少跨 Run 失败聚类、根因归因与离线基准对比 |
| `evolution_findings` / `evolution_proposals`（`flow-api/src/routes/eval_evolution.rs`） | 具备发现条目、Level 0–3 提案、`anchor-*` 冻结锚点拦截与状态机字段 | 纯被动 CRUD：`release_proposal` **仅在 `asset_kind == "rule"` 时写入一条规则**，尚未支持真实改写 Role / Prompt / Skill / ToolHub / Workflow 拓扑 |
| `evo_replays`（`flow-api/src/routes/eval_replay.rs`） | 具备 `evo_replays` 记录与 `compute_beta_binomial_score`（7 天半衰期后验打分） | **核心缺口**：当前 `execute_proposal_replay` 仅对历史 `source_run_id` 重算六维指标（`deterministic_reeval`），**并未在沙箱中真正应用候选补丁重跑任务** |
| `canary_proposal` & `run_asset_pins`（迁移 `009` / `025`） | 可在提案表写入 `canary_percent`，在 `run_asset_pins` 记录资产版本绑定 | 控制面与启动链（`run_launch.rs`）尚未实现按流量权重分流候选版本的 Canary Router，也无退化自动回滚守护 |
| `run_checkpoints` / `fork_replay`（迁移 `023`） | 已支持按超步保存检查点与非破坏性分叉重放对比 | 尚未与 `evolution_proposals` 的真实影子回放实验打通 |

### 2.2 上游 `ZhuYe` 已有单机原语（可直接复用为 RSI 组件）

| 上游 Crate | 既有原语 | 在未来 RSI 体系中的角色 |
|---|---|---|
| `zhuye_eval` | `EvalRunner`（Assertions-First + `LlmJudge`）、10 类确定性断言、`pass@k` / `pass^k` 稳定性度量、`RegressionGate`、`EarlyStopper` | 承担 **L0 基准评测引擎**，消除伪回放 |
| `zhuye_skills` | `candidates`（`.zhuye/skills-candidates/` 隔离暂存、SHA-256 防篡改、供应链扫描）、`script_guard`（文字体系幻觉门禁 + 容量守卫）、`SkillMetrics` | 承担 **L1 技能自迭代隔离闸门**，拦截小模型幻觉与技能膨胀 |
| `zhuye_memory` | `Consolidator`（无 LLM 确定性巩固）、`ErrorSolutionCache`（错误指纹 → 已验证解法缓存）、混合 BM25+向量 RRF 检索 | 承担 **跨 Run 经验沉淀与常见故障秒级自愈知识库** |
| `zhuye_model_routing` | `PositiveRecoveryTracker`（账号级 vs 单 Agent 回合级故障分离 + 正证据冷却解除） | 承担 **L1 模型路由健康归因与自适应降级依据** |
| `zhuye_discussion` | `DiscussionOrchestrator` + `CouncilRunner`（多 Subagent 轮次辩论 + 主 Agent 结构化裁决） | 承担 **根因诊断与提案红蓝博弈评审团** |

---

## 3. 与四大底座能力的协同依赖关系

为什么必须先完成「多 Subagent 讨论与工具自迭代」「通用子工作流挂起唤醒」「节点级运行时隔离」「四级极限沙箱快照」四项基础能力，再启动 RSI？因为它们共同构成 RSI 闭环的执行基础设施：

```mermaid
flowchart TB
    subgraph Foundation["四大基础设施底座 (前置落地)"]
        F1["底座 1: 多 Subagent 讨论 + 工具自创建/自迭代<br/>(CouncilRunner + Tool-Forge + toolhub_invocations)"]
        F2["底座 2: 通用子工作流挂起唤醒<br/>(subflow_invocations + WaitingSubflow + invoke_subworkflow)"]
        F3["底座 3: Agent 节点运行时与能力独立隔离<br/>(AgentRuntimeProfile + RunSandboxPool + NodeContextReceipt)"]
        F4["底座 4: 四级极限沙箱快照<br/>(zhuye_sandbox::tiered + gVisor runsc + 唤醒腾挪)"]
    end

    subgraph RSI["全栈分级 RSI 闭环 (本文规划范围)"]
        O["1. 观测与失败聚类<br/>(Telemetry / RunEval / ToolMetrics / CI Failures)"]
        D["2. 多 Subagent 根因辩论与假设生成<br/>(正方优化 / 反方挑刺 / 安全审校 -> 裁决提案)"]
        E["3. 真实沙箱分叉回放与锚点评测<br/>(Checkpoint Fork + zhuye_eval pass^k + 零回归)"]
        C["4. 受控灰度路由与 Beta-Binomial 门禁<br/>(Canary Router + 统计显著性 + 自动熔断回滚)"]
        P["5. 原子晋升或自举 PR 提交<br/>(L1/L2 资产发布 | L3 跨仓 PR + 人工审批)"]
        O --> D --> E --> C --> P --> O
    end

    F1 -->|"提供辩论评审团与工具迭代流水线"| D
    F2 -->|"支持主流程挂起触发诊断/修复/验证子流"| E
    F3 -->|"保证对照组与实验组运行态严格零串扰"| E
    F4 -->|"以百毫秒快照池支撑高密度并发影子回放"| E
```

---

## 4. 四级渐进式 RSI 分层架构（L0 → L3）

### 4.1 L0：不可变锚点与真实评测底座（RSI 的地基）

L0 解决「**怎么证明这次进化是真的变好，而不是过拟合或刷分**」：

1. **双层评测集设计**：
   - **冻结锚点集（Anchored Golden Suite）**：每个项目与平台核心维护一组带 SHA-256 指纹与只读锁（`anchored = true`）的经典任务、边界用例与安全对抗用例；任何进化提案**禁止修改锚点集**，且锚点集必须满足 **零回归（Zero Regression）**。
   - **盲测留出集（Blind Holdout Suite）**：仅在晋升终审阶段由系统只读挂载评估，不对生成提案的 Agent 暴露具体样例内容，防止 Prompt/工具针对训练集“背答案”。
2. **真实沙箱影子回放（替代现有伪回放）**：
   - 给定一条 `evolution_proposal`，系统选取关联的失败源 Run（通过 `run_checkpoints` 定位故障前检查点）+ 锚点任务集，利用 **gVisor `Snapshot` 暖模板**快速克隆对照环境（Baseline）与实验环境（Candidate，应用补丁后的 Role/Skill/Tool/Workflow）；
   - 双环境均运行 `zhuye_eval::EvalRunner`：**确定性断言先行（Assertions-First）**，全绿后再对非确定性维度运行盲评 `LlmJudge`，并在关键任务上执行 `k=3` 次采样校验 **`pass^k` 稳定性**（防止偶然一次撞大运通过）。
3. **帕累托多目标效用函数**：
   进化判定不依赖单一分数，而是综合四维约束：
   - **硬约束（一票否决）**：安全红线违规 = 0、锚点回归 = 0、契约/Schema 错误 = 0；
   - **目标效用**：$$\Delta U = w_q \cdot \Delta \text{PassRate} + w_r \cdot \Delta \text{Stability}(pass^k) - w_c \cdot \Delta \text{Cost} - w_t \cdot \Delta \text{Latency}$$
   - 只有当硬约束全满足、$\Delta U > \epsilon$，且经 `compute_beta_binomial_score` 后验下界显著优于基线时，提案才允许进入 `pending_review` 或 `canary`。

### 4.2 L1：平台运行资产自迭代（低风险、高频闭环）

L1 覆盖 `ZhuYe-Flow` 项目内可版本化的声明式资产：**Rule、Prompt、Agent Role、Skill、ToolHub 工具、Model Routing 策略**：

1. **触发源（Observe）**：
   - `run_evaluations` 连续退化（同一工作流近 $N$ 次 Run 失败率/返工率/审批驳回率突增）；
   - `toolhub_invocations` 显示某工具错误率超过阈值或高频触发异常模式；
   - 人工在审批驳回或 Issue 复盘中给出明确纠偏反馈。
2. **多 Subagent 诊断与提案（Diagnose & Hypothesize）**：
   - 自动拉起独立诊断子工作流，调用上游 `CouncilRunner` 召开三方辩论：
     - **优化者（Proposer）**：聚合同类失败 Trace / Rollout，定位根因并起草最小差异补丁；
     - **挑刺者（Red-Teamer）**：专门寻找该补丁可能破坏的历史场景、过度特化或副作用；
     - **安全审校（Guardian）**：校验是否触碰冻结锚点、凭据泄露、权限扩大或文字体系幻觉（调用 `zhuye_skills::script_guard`）；
   - 主 Agent 汇总生成带 `rationale`、`diff_json`、`patch_content` 与预期收益指标的 `evolution_proposal`。
3. **隔离候选区与真实回放（Verify）**：
   - Skill 候选落盘隔离区（复用 `zhuye_skills::candidates`），ToolHub 候选复用 `builtin-tool-forge` 的 `iterate_existing` 回归流水线，Rule/Role/Prompt 候选以草稿版本进入 L0 真实影子回放。
4. **受控灰度路由与自动熔断（Canary & Rollback）**：
   - 在 `flow-storage::run_launch::freeze_snapshot` 中接入 **Canary Router**：按 `canary_percent`（如 `10% → 30% → 100%`）对新发起的非锚点 Run 注入候选资产版本，并在 `run_asset_pins` 精确记账每次 Run 命中的是 `baseline` 还是 `candidate`；
   - 后台评估循环持续比对两组的真实线上六维评分与 `Beta-Binomial` 后验；一旦实验组出现显著退化或安全告警，**自动触发熔断回滚至 0%** 并记录教训沉淀进 `zhuye_memory`（防止重复提出同类无效补丁）。

### 4.3 L2：工作流拓扑与运行时自迭代（中风险、人工审批把关）

L2 将进化对象提升至 **工作流 DAG 结构与节点运行时配置**：
- **瓶颈挖掘**：基于 `node_runs.phase_timings`、返工热力图（`rework_count`）与 `NodeContextReceipt` 分析：
  - 识别无数据依赖却串行执行的节点链 → 提议改为并行分支 + `Join` 节点；
  - 识别某 Agent 节点频繁因同类低级错误被打回下游 → 提议前置确定性 `VerificationGate` 或补充专属 ToolHub 校验工具；
  - 识别某节点上下文膨胀或镜像/工具冗余 → 提议拆分为独立 `AgentRuntimeProfile` 或下沉为可复用 `SubFlow`；
- **执行形式**：生成标准 `WorkflowDeltaSpec`（`extends` 增量补丁），经 `flow-domain` 拓扑校验 + 预检 + L0 影子回放对比耗时/成本/通过率后，**必须经项目维护者人工审批**方可创建工作流新修订版本。

### 4.4 L3：项目自身代码库自举迭代（Self-Hosting Codebase RSI for `ZhuYe` & `ZhuYe-Flow`）

L3 是最高阶形态——让 **`ZhuYe-Flow` 驱动自身（以及上游 `ZhuYe`）的代码仓库持续自我演进**，形成受强工程门禁约束的软件工程自举闭环：

```mermaid
flowchart LR
    T["1. 信号摄入<br/>CI 失败 / 生产异常 Trace /<br/>用户 Issue / 性能基准退化"]
    C["2. 多 Subagent 架构评审<br/>对照 AGENTS.md 红线与 LESSONS.md<br/>产出最小改动方案"]
    W["3. 隔离沙箱研发<br/>独立 Git Worktree +<br/>gVisor Snapshot 沙箱编码"]
    R["4. 反假绿测试验证<br/>先证旧代码新测试 FAIL<br/>再证新代码全绿 PASS"]
    G["5. 四层确定性门禁<br/>make pr / make main / make e2e<br/>+ 冻结锚点基准零退化"]
    S["6. 独立只读安全审校<br/>核查安全宪法不可变边界<br/>与红线 1-4 零违背"]
    H["7. 自动提 PR + 证据包<br/>(Diff + 测试日志 + 基准对比)<br/>强制人类维护者终审合入"]

    T --> C --> W --> R --> G --> S --> H
```

#### L3 跨仓自举协同协议（严守只读子模块红线）

因为 `ZhuYe-Flow` 以只读 git submodule `zhuye-agent/` 消费上游 `ZhuYe`，L3 自举必须遵守严格的**两阶段跨仓流水线**：
1. **单仓边界判定**：多 Subagent 架构评审首先判定改动归属：
   - 仅涉及控制面/PG 仓储/DAG 调度/Web Studio → 仅在 `ZhuYe-Flow` 仓库分支自举；
   - 涉及核心 Agent 循环/工具/沙箱/讨论/评估原语 → 必须在 **`ZhuYe` 仓库独立触发上游自举工作流**，先验证 `ZhuYe` 自身全套门禁并等待人类合入 `ZhuYe` `main`；
2. **下游自动跟进**：上游 `ZhuYe` `main` 合入后，事件触发 `ZhuYe-Flow` 的「子模块同步与镜像校验工作流」：自动执行 `git submodule update --remote zhuye-agent`、核对根 `Cargo.toml` 镜像、运行 `make pr && make main` 并向人类提交同步 PR。
3. **错题自动沉淀**：凡 L3 提案被人类驳回或合入后回滚，自动提炼「规则 + 现象证据」草稿写入 `docs/LESSONS.md` 候选区，经确认后作为后续 L3 架构评审的硬约束输入，防止系统犯同一种错误两次。

---

## 5. RSI 安全宪法（Safety Constitution）与防刷分红线

为确保递归自我改进永远处于人类可控轨道，定义以下**机器强制校验的安全宪法**：

### 5.1 绝对不可自修改区（Immutable Core — 机器路径锁死）

任何 RSI 提案（包括 L1/L2/L3）在进入执行与提交前，均须经确定性路径/资产守卫拦截，**严禁自动修改**以下目标（命中即硬拒并记录审计事件）：
1. **评测与锚点真相源**：所有标记 `anchored = true` 或 `anchor-*` 的基准测试集、盲测留出集、`flow-domain/src/run_eval.rs` 评分权重公式与 `zhuye_eval` 断言校验核心；
2. **认证、授权与凭据边界**：`flow-api/src/auth*.rs`、`flow-domain/src/rbac.rs`、`flow-domain/src/vault.rs`、`crates/resources/permissions/`、`crates/resources/secrets/`；
3. **沙箱与隔离红线**：`zhuye_sandbox` 的 fail-closed 策略、`UntrustedGate`、`ip_safety` SSRF 防护、`sandbox_egress` 白名单代理与 `flow-sandbox-exec` 密钥剥离逻辑；
4. **RSI 自身治理与审批闸门**：本安全宪法白/黑名单校验器、L2/L3 强制人工审批关口、Beta-Binomial 统计显著性下限与熔断阈值。

### 5.2 运行期防失控护栏

| 护栏维度 | 机制设计 |
|---|---|
| **预算熔断（Budget Cap）** | 按项目/平台维度设置每日最大 RSI 提案数、最大回放沙箱并发数与最大 Token/美元预算，超额自动挂起 |
| **连续回滚冻结（Circuit Breaker）** | 同一资产或同一项目连续发生 2 次灰度退化回滚后，自动将该进化通道置为 `paused_by_circuit_breaker`，须人工复盘后解锁 |
| **反刷分与多样性保护** | 禁止单个进化周期仅删减测试或放宽验证门禁来提高通过率（L3 反假绿守卫 + 测试覆盖率只增不减约束）；保留资产历史谱系（MAP-Elites / 帕累托前沿），防止所有 Prompt/Role 坍塌为单一局部最优 |
| **幻觉与容量守卫** | 所有自动生成的 Skill/Rule/Tool 描述强制过 `zhuye_skills::script_guard::detect_unexpected_script_drift` 与容量上限校验 |

---

## 6. 未来概念数据模型与状态机草案（供立项参考）

> 以下表结构为未来立项参考设计，**本轮不创建迁移文件**。

| 概念表 | 核心职责 | 关键字段草案 |
|---|---|---|
| `rsi_benchmarks` | 管理冻结锚点集与盲测留出集 | `id`, `project_id`, `key`, `suite_kind` (`anchored`\|`holdout`), `cases_json`, `sha256_seal`, `immutable` (`TRUE`), `created_by` |
| `rsi_experiments` | 记录真实沙箱影子回放对照实验（取代伪回放） | `id`, `proposal_id`, `benchmark_id`, `baseline_run_ids`, `candidate_run_ids`, `pass_at_k`, `pass_power_k`, `pareto_delta_json`, `zero_regression_ok`, `verdict` |
| `rsi_canary_routes` | 控制面 `run_launch` 消费的流量灰度规则 | `id`, `project_id`, `asset_kind`, `asset_key`, `baseline_ref`, `candidate_ref`, `canary_percent`, `min_samples`, `status` (`active`\|`promoted`\|`rolled_back`), `circuit_breaker_tripped` |
| `rsi_constitution_audit` | 记录宪法守卫拦截与人工放行审计 | `id`, `proposal_id`, `target_paths`, `decision` (`allowed`\|`blocked_immutable`), `rule_violated`, `created_at` |

### 提案全生命周期状态机

```mermaid
stateDiagram-v2
    [*] --> Observed: 失败聚类 / 指标退化 / 工具异常
    Observed --> Debating: 启动多 Subagent 根因辩论
    Debating --> Rejected: 无效问题 / 触碰安全宪法
    Debating --> Drafting: 产出结构化候选补丁
    Drafting --> ShadowReplay: 隔离沙箱真实分叉回放 + 锚点评测
    ShadowReplay --> Rejected: 断言失败 / 锚点回归 / 效用无提升
    ShadowReplay --> PendingReview: 硬约束全绿 + 后验显著提升
    PendingReview --> Rejected: 人工驳回 (沉淀至 LESSONS)
    PendingReview --> Canary: 批准灰度 (L1) / 提 PR 等待合入 (L3)
    Canary --> RolledBack: 线上退化触发熔断 -> 立即切回 0%
    Canary --> Promoted: 样本达标且后验显著胜出 -> 全量发布
    RolledBack --> [*]
    Promoted --> [*]
    Rejected --> [*]
```

---

## 7. 分阶段演进路线图与量化解锁门槛

| 阶段 | 核心交付范围 | 自动化等级 | 晋升下一阶段的量化门槛 |
|---|---|---|---|
| **Phase 0：基础设施就绪（当前正在推进）** | 完成需求 1–4 底座（子流挂起唤醒、节点运行时隔离、多 Subagent 讨论与造工具、gVisor 四级快照） | 基础设施层 | 四项能力全套 `make pr` / `make main` / `make e2e` 全绿 |
| **Phase 1：L0 真实回放与冻结锚点立项** | 建立 `rsi_benchmarks` 冻结锚点集；用真实沙箱分叉 + `zhuye_eval` 替换 `eval_replay.rs` 的伪回放；落盘安全宪法路径守卫 | 全只读观测 + 真实离线实验 | 离线影子回放与真实线上表现相关性 ≥ 0.85；宪法守卫拦截测试 100% 通过 |
| **Phase 2：L1 资产半自动闭环** | 打通 Rule / Prompt / Role / Skill / ToolHub 的多 Subagent 诊断 → 真实回放 → Canary Router 灰度 → 自动熔断回滚（全流程保留人工审批发布） | 半自动（人工点批灰度与晋升） | 连续 20 次 L1 提案零安全事故、锚点零回归、灰度回滚演练平均恢复耗时 < 30s |
| **Phase 3：L1 低风险自动灰度 + L2 拓扑建议** | 低风险只读资产（如规则/Prompt 局部微调）允许自动进入 10% 灰度；开放 L2 工作流拓扑 Delta 建议（强制人工审批） | L1 低风险半自治 / L2 强人工把关 | L1 自动灰度误放行率 < 5%；L2 采纳提案平均降低耗时或返工率 ≥ 15% |
| **Phase 4：L3 跨仓代码自举 PR 流水线** | 对 `ZhuYe` 与 `ZhuYe-Flow` 自身仓库开放受控 RSI 研发工作流，自动修复确定性 Bug / 补齐单测 / 性能优化并提交带完整证据包的 PR（**永久保留人类合入最终裁决权**） | 自举提 PR / 人类终审合入 | 反假绿验证 100% 留痕；CI 首轮通过率 ≥ 80%；人类 PR 一次审过率持续提升 |

---

## 8. 关键风险与缓解矩阵

| 风险 | 典型表现 | 核心缓解手段 |
|---|---|---|
| **Goodhart 刷分** | 进化补丁通过缩短回复、跳过校验或迎合 Judge 措辞拉高分数 | Assertions-First 确定性硬断言 + 不可变冻结锚点集 + 盲测留出集 |
| **级联退化** | 多个资产同时灰度叠加导致定位困难或连锁故障 | 单项目同时间仅允许同维度单实验灰度 + `run_asset_pins` 精确归因 + 连续回滚熔断 |
| **沙箱与 Token 成本失控** | 频繁影子回放耗尽宿主机内存与模型预算 | 复用 `zhuye_sandbox::tiered` gVisor 极限快照池（0 RAM 沉降 + 百毫秒唤醒）+ 每日预算封顶 |
| **小模型幻觉污染资产库** | 后台总结/提炼引入非法字符、错误配置或膨胀无用技能 | 上游 `zhuye_skills::script_guard` 文字体系守卫 + 容量上限 + `candidates` 隔离审校 |
| **模型版本漂移误归因** | 上游 LLM 厂商静默升级导致基线波动，被误判为提案收益/退化 | 同一实验内 Baseline 与 Candidate 采用配对并发（Paired A/B）同步跑在同一模型版本上 |
