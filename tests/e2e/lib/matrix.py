"""声明式穷举参数矩阵：确定性 Pairwise（2-way）组合生成与失败继续收集执行器。

零外部依赖，用于在不触发笛卡尔积爆炸的前提下保证高风险参数组合的 100% 两两覆盖，
并支持 ``collect_all`` 模式一次运行暴露所有子用例缺陷。
"""

from __future__ import annotations

import itertools
import time
import traceback
from dataclasses import dataclass, field
from typing import Any, Callable, Mapping, Sequence


def generate_pairwise(
    dimensions: Mapping[str, Sequence[Any]],
) -> list[dict[str, Any]]:
    """确定性贪心 Pairwise（2-way）生成器。

    保证任意两个维度的全部取值对至少在结果中出现一次；单维度时退化为全量枚举。
    """
    keys = list(dimensions.keys())
    if not keys:
        return []
    for k in keys:
        if not dimensions[k]:
            raise ValueError(f"维度 `{k}` 取值列表不能为空")
    if len(keys) == 1:
        k0 = keys[0]
        return [{k0: v} for v in dimensions[k0]]

    # 收集所有待覆盖的二元取值对 (i, j, vi, vj)
    uncovered: set[tuple[int, int, int, int]] = set()
    sizes = [len(dimensions[k]) for k in keys]
    for i in range(len(keys)):
        for j in range(i + 1, len(keys)):
            for vi in range(sizes[i]):
                for vj in range(sizes[j]):
                    uncovered.add((i, j, vi, vj))

    rows: list[list[int]] = []
    # 全组合规模较小时直接穷举候选，保证贪心选出最紧凑覆盖集
    total_cartesian = 1
    for s in sizes:
        total_cartesian *= s

    if total_cartesian <= 2048:
        candidates = list(itertools.product(*(range(s) for s in sizes)))
        while uncovered:
            best_cand: tuple[int, ...] | None = None
            best_gain = -1
            for cand in candidates:
                gain = 0
                for i in range(len(keys)):
                    for j in range(i + 1, len(keys)):
                        if (i, j, cand[i], cand[j]) in uncovered:
                            gain += 1
                if gain > best_gain:
                    best_gain = gain
                    best_cand = cand
            assert best_cand is not None and best_gain > 0
            rows.append(list(best_cand))
            for i in range(len(keys)):
                for j in range(i + 1, len(keys)):
                    uncovered.discard((i, j, best_cand[i], best_cand[j]))
    else:
        # 大规模空间逐维贪心填充，保持完全确定性与快速收敛
        while uncovered:
            seed_pair = min(uncovered)
            i0, j0, vi0, vj0 = seed_pair
            row: list[int | None] = [None] * len(keys)
            row[i0] = vi0
            row[j0] = vj0
            for k_idx in range(len(keys)):
                if row[k_idx] is not None:
                    continue
                best_v = 0
                best_score = -1
                for v in range(sizes[k_idx]):
                    score = 0
                    for other_idx, other_val in enumerate(row):
                        if other_val is None:
                            continue
                        pair = (
                            (k_idx, other_idx, v, other_val)
                            if k_idx < other_idx
                            else (other_idx, k_idx, other_val, v)
                        )
                        if pair in uncovered:
                            score += 1
                    if score > best_score:
                        best_score = score
                        best_v = v
                row[k_idx] = best_v
            final_row = [int(v if v is not None else 0) for v in row]
            rows.append(final_row)
            for i in range(len(keys)):
                for j in range(i + 1, len(keys)):
                    uncovered.discard((i, j, final_row[i], final_row[j]))

    return [{keys[i]: dimensions[keys[i]][r[i]] for i in range(len(keys))} for r in rows]


@dataclass(frozen=True)
class SubcaseSpec:
    """单个矩阵子用例定义。"""

    id: str
    fn: Callable[[], None]
    meta: dict[str, Any] = field(default_factory=dict)


@dataclass
class SubcaseResult:
    """单个矩阵子用例执行结果。"""

    id: str
    status: str  # "passed" | "failed"
    elapsed_secs: float
    error_type: str | None = None
    error: str | None = None
    traceback: str | None = None
    meta: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "id": self.id,
            "status": self.status,
            "elapsed_secs": self.elapsed_secs,
        }
        if self.error_type:
            out["error_type"] = self.error_type
        if self.error:
            out["error"] = self.error
        if self.traceback:
            out["traceback"] = self.traceback
        if self.meta:
            out["meta"] = self.meta
        return out


class SubcaseBatchFailure(AssertionError):
    """子用例批次中存在 1 条或以上失败时抛出的汇总异常。"""

    def __init__(self, suite_name: str, results: list[SubcaseResult]) -> None:
        self.suite_name = suite_name
        self.results = results
        failed = [r for r in results if r.status == "failed"]
        lines = [
            f"{suite_name}: {len(failed)}/{len(results)} 个子用例失败：",
        ]
        for r in failed:
            lines.append(f"  - [{r.id}] {r.error_type}: {r.error}")
        super().__init__("\n".join(lines))


def run_subcases(
    suite_name: str,
    cases: Sequence[SubcaseSpec],
    *,
    collect_all: bool = True,
    on_result: Callable[[SubcaseResult], None] | None = None,
) -> list[SubcaseResult]:
    """执行一组矩阵子用例；``collect_all=True`` 时失败后继续跑完其余条目以一次暴露全部问题。"""
    results: list[SubcaseResult] = []
    for case in cases:
        t0 = time.monotonic()
        try:
            case.fn()
            res = SubcaseResult(
                id=case.id,
                status="passed",
                elapsed_secs=round(time.monotonic() - t0, 3),
                meta=dict(case.meta),
            )
            print(f"    [SUB PASS] {suite_name}::{case.id} ({res.elapsed_secs}s)", flush=True)
        except BaseException as exc:  # noqa: BLE001
            res = SubcaseResult(
                id=case.id,
                status="failed",
                elapsed_secs=round(time.monotonic() - t0, 3),
                error_type=type(exc).__name__,
                error=str(exc),
                traceback=traceback.format_exc(),
                meta=dict(case.meta),
            )
            print(
                f"    [SUB FAIL] {suite_name}::{case.id} ({res.elapsed_secs}s): "
                f"{type(exc).__name__}: {exc}",
                flush=True,
            )
            results.append(res)
            if on_result is not None:
                on_result(res)
            if not collect_all:
                raise SubcaseBatchFailure(suite_name, results) from exc
            continue
        results.append(res)
        if on_result is not None:
            on_result(res)

    if any(r.status == "failed" for r in results):
        raise SubcaseBatchFailure(suite_name, results)
    return results
