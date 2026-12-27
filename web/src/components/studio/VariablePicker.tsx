import { useEffect, useMemo, useRef, useState } from "react";
import type { VariableRefOption } from "../../studio/variableRefs";

interface Props {
  options: VariableRefOption[];
  onInsert: (expression: string) => void;
  label?: string;
}

/** 前置变量拾取弹出按钮：按运行输入 / 默认变量 / 上游节点分组搜索并一键插入严格模式 Jinja 引用。 */
export function VariablePicker({ options, onInsert, label = "插入变量 {{}}" }: Props) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [typeFilter, setTypeFilter] = useState<string>("all");
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDocDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onDocDown);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDocDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return options.filter((o) => {
      if (typeFilter !== "all" && o.valueType !== typeFilter) return false;
      if (!q) return true;
      return (
        o.path.toLowerCase().includes(q) ||
        o.label.toLowerCase().includes(q) ||
        o.group.toLowerCase().includes(q) ||
        (o.description?.toLowerCase().includes(q) ?? false)
      );
    });
  }, [options, query, typeFilter]);

  const grouped = useMemo(() => {
    const map = new Map<string, VariableRefOption[]>();
    for (const opt of filtered) {
      const list = map.get(opt.group) ?? [];
      list.push(opt);
      map.set(opt.group, list);
    }
    return Array.from(map.entries());
  }, [filtered]);

  return (
    <div ref={rootRef} style={{ position: "relative", display: "inline-block" }}>
      <button
        type="button"
        className="zf-btn"
        aria-haspopup="listbox"
        aria-expanded={open}
        style={{ fontSize: "0.71rem", padding: "0.14rem 0.48rem" }}
        onClick={() => setOpen((v) => !v)}
      >
        {label}
      </button>
      {open && (
        <div
          className="zf-card"
          role="listbox"
          aria-label="前置变量列表"
          style={{
            position: "absolute",
            right: 0,
            top: "calc(100% + 4px)",
            zIndex: 320,
            width: 320,
            maxHeight: 340,
            overflowY: "auto",
            padding: "0.55rem",
            display: "grid",
            gap: "0.45rem",
            borderColor: "var(--border-strong)",
          }}
        >
          <div style={{ display: "flex", gap: 4 }}>
            <input
              autoFocus
              className="zf-input"
              style={{ fontSize: "0.74rem", padding: "0.28rem 0.45rem" }}
              placeholder="搜索变量路径或描述…"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <select
              className="zf-select"
              style={{ width: 92, fontSize: "0.72rem", padding: "0.2rem 0.3rem" }}
              value={typeFilter}
              onChange={(e) => setTypeFilter(e.target.value)}
            >
              <option value="all">全部类型</option>
              <option value="string">string</option>
              <option value="number">number</option>
              <option value="object">object</option>
              <option value="array">array</option>
              <option value="artifact">artifact</option>
            </select>
          </div>
          {grouped.length === 0 ? (
            <div style={{ fontSize: "0.74rem", color: "var(--text-muted)", padding: "0.4rem 0" }}>
              当前节点没有匹配的前置变量。
            </div>
          ) : (
            grouped.map(([group, list]) => (
              <div key={group} style={{ display: "grid", gap: 2 }}>
                <div style={{ fontSize: "0.68rem", color: "var(--text-muted)", fontWeight: 600, padding: "2px 4px" }}>
                  {group}
                </div>
                {list.map((opt) => (
                  <button
                    key={opt.expression}
                    type="button"
                    role="option"
                    aria-selected={false}
                    className="zf-nav-item"
                    style={{
                      justifyContent: "space-between",
                      padding: "0.28rem 0.45rem",
                      gap: 6,
                      textAlign: "left",
                    }}
                    onClick={() => {
                      onInsert(opt.expression);
                      setOpen(false);
                      setQuery("");
                    }}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontFamily: "var(--font-mono)", fontSize: "0.72rem", color: "var(--text-primary)", overflow: "hidden", textOverflow: "ellipsis" }}>
                        {opt.path}
                      </div>
                      {opt.description && (
                        <div style={{ fontSize: "0.66rem", color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis" }}>
                          {opt.description}
                        </div>
                      )}
                    </div>
                    <span className="zf-badge" style={{ fontSize: "0.62rem", padding: "0 0.35rem", flexShrink: 0 }}>
                      {opt.valueType}
                    </span>
                  </button>
                ))}
              </div>
            ))
          )}
        </div>
      )}
    </div>
  );
}
