#!/usr/bin/env python3
"""PostgreSQL 只读表体积与脱敏 SQL 模板耗时画像脚本（零明文参数输出）。"""

import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path


def run_psql(db_url: str, sql: str) -> str:
    proc = subprocess.run(
        ["psql", db_url, "-At", "-F", "\t", "-c", sql],
        check=True,
        capture_output=True,
        text=True,
    )
    return proc.stdout.strip()


def hash_template(sql_text: str) -> str:
    return hashlib.sha256(sql_text.encode("utf-8", errors="ignore")).hexdigest()[:16]


def collect_report(db_url: str, top_n: int) -> dict:
    table_sql = (
        "SELECT relname, pg_total_relation_size(relid), COALESCE(n_live_tup, 0) "
        "FROM pg_stat_user_tables ORDER BY pg_total_relation_size(relid) DESC "
        f"LIMIT {max(1, min(top_n, 100))};"
    )
    tables = []
    for line in run_psql(db_url, table_sql).splitlines():
        parts = line.split("\t")
        if len(parts) == 3:
            tables.append({
                "table": parts[0],
                "total_bytes": int(parts[1]),
                "estimated_rows": int(parts[2]),
            })

    ext_exists = run_psql(
        db_url,
        "SELECT 1 FROM pg_extension WHERE extname = 'pg_stat_statements';",
    )
    statements = []
    if ext_exists == "1":
        stmt_sql = (
            "SELECT query, calls, round(mean_exec_time::numeric, 3), round(total_exec_time::numeric, 3), rows "
            f"FROM pg_stat_statements ORDER BY total_exec_time DESC LIMIT {max(1, min(top_n, 100))};"
        )
        for line in run_psql(db_url, stmt_sql).splitlines():
            parts = line.split("\t")
            if len(parts) == 5:
                statements.append({
                    "sql_hash": hash_template(parts[0]),
                    "calls": int(parts[1]),
                    "mean_ms": float(parts[2]),
                    "total_ms": float(parts[3]),
                    "rows": int(parts[4]),
                })

    return {
        "pg_stat_statements_enabled": ext_exists == "1",
        "largest_tables": tables,
        "top_statements": statements,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Collect redacted PostgreSQL table & query-template metrics.")
    parser.add_argument("--database-url", default=os.environ.get("DATABASE_URL", ""))
    parser.add_argument("--top", type=int, default=20)
    parser.add_argument("--out", default="")
    args = parser.parse_args()

    if not args.database_url:
        print("缺少 --database-url 或 DATABASE_URL", file=sys.stderr)
        return 2

    report = collect_report(args.database_url, args.top)
    rendered = json.dumps(report, indent=2, ensure_ascii=False)
    if args.out:
        out_path = Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(rendered + "\n", encoding="utf-8")
        print(f"已写入画像报告: {out_path}")
    else:
        print(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
