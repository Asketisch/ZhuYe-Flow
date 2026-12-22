"""声明式 E2E 场景注册表与 DAG 拓扑依赖解析器。"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Callable

from .context import E2EContext

ScenarioFn = Callable[[E2EContext], None]


@dataclass(frozen=True)
class ScenarioSpec:
    """单个端到端测试场景的声明式元数据。"""

    name: str
    fn: ScenarioFn
    depends_on: tuple[str, ...] = ()
    tags: tuple[str, ...] = ("core",)
    description: str = ""


def resolve_scenarios(
    specs: list[ScenarioSpec],
    selected_names: list[str] | None = None,
    selected_tags: list[str] | None = None,
) -> list[ScenarioSpec]:
    """根据场景名/标签筛选并按拓扑顺序自动补齐所有前置依赖场景。

    - 若同时为空，返回全量场景（按依赖拓扑顺序）；
    - 若传入未知场景名或检测到循环依赖，立即抛出 ``ValueError``。
    """
    by_name: dict[str, ScenarioSpec] = {}
    order_index: dict[str, int] = {}
    for idx, spec in enumerate(specs):
        if spec.name in by_name:
            raise ValueError(f"重复的场景名称: {spec.name}")
        by_name[spec.name] = spec
        order_index[spec.name] = idx

    # 先校验全部依赖存在性，避免未选中场景藏匿断链
    for spec in specs:
        for dep in spec.depends_on:
            if dep not in by_name:
                raise ValueError(f"场景 `{spec.name}` 依赖不存在的前置场景 `{dep}`")

    targets: set[str] = set()
    has_filter = False

    if selected_names:
        has_filter = True
        for name in selected_names:
            cleaned = name.strip()
            if not cleaned:
                continue
            if cleaned not in by_name:
                available = ", ".join(s.name for s in specs)
                raise ValueError(f"未知场景 `{cleaned}`（可选: {available}）")
            targets.add(cleaned)

    if selected_tags:
        has_filter = True
        tag_set = {t.strip() for t in selected_tags if t.strip()}
        for spec in specs:
            if tag_set & set(spec.tags):
                targets.add(spec.name)

    if not has_filter:
        targets = set(by_name.keys())

    # 反向展开所有必需前置依赖并执行三色 DFS 检测循环依赖
    resolved: list[ScenarioSpec] = []
    state: dict[str, int] = {}  # 0/缺席=未访问, 1=访问中, 2=已完成

    def visit(name: str, stack: list[str]) -> None:
        st = state.get(name, 0)
        if st == 2:
            return
        if st == 1:
            cycle = " -> ".join(stack[stack.index(name) :] + [name])
            raise ValueError(f"检测到场景循环依赖: {cycle}")
        state[name] = 1
        spec = by_name[name]
        for dep in sorted(spec.depends_on, key=lambda d: order_index[d]):
            visit(dep, stack + [name])
        state[name] = 2
        resolved.append(spec)

    for name in sorted(targets, key=lambda n: order_index[n]):
        visit(name, [])

    return resolved
