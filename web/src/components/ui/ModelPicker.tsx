import { useEffect, useMemo, useRef, useState } from "react";
import { IconChevronDown, IconSearch, IconSettings } from "./Icons";

export interface ModelPickerOption {
  id: string;
  label: string;
  group: string;
  description?: string;
}

interface Props {
  value: string;
  options: ModelPickerOption[];
  onChange: (modelId: string) => void;
  searchPlaceholder?: string;
  showAllLabel?: string;
  collapseLabel?: string;
  noMatchLabel?: string;
  customUseLabel?: string;
  allowCustomValue?: boolean;
  onOpenSettings?: () => void;
  settingsLabel?: string;
  width?: number | string;
}

/**
 * 精简分组模型选择器：每组默认展示 Top 3 + 当前选中项，可展开全部、支持模糊搜索与自定义模型直选。
 */
export function ModelPicker({
  value,
  options,
  onChange,
  searchPlaceholder = "Search model…",
  showAllLabel = "Show all",
  collapseLabel = "Collapse",
  noMatchLabel = "No matching model",
  customUseLabel = "Use",
  allowCustomValue = true,
  onOpenSettings,
  settingsLabel = "Configure models & API",
  width = 185,
}: Props) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [expandedGroups, setExpandedGroups] = useState<Record<string, boolean>>({});
  const [activeIdx, setActiveIdx] = useState(0);
  const wrapRef = useRef<HTMLDivElement | null>(null);

  const activeOption = useMemo(
    () => options.find((o) => o.id === value) ?? null,
    [options, value],
  );

  const trimmedQuery = query.trim();

  const grouped = useMemo(() => {
    const q = trimmedQuery.toLowerCase();
    const map = new Map<string, ModelPickerOption[]>();
    for (const opt of options) {
      if (
        q &&
        !opt.label.toLowerCase().includes(q) &&
        !opt.id.toLowerCase().includes(q) &&
        !opt.group.toLowerCase().includes(q) &&
        !(opt.description && opt.description.toLowerCase().includes(q))
      ) {
        continue;
      }
      const list = map.get(opt.group) ?? [];
      list.push(opt);
      map.set(opt.group, list);
    }

    return Array.from(map.entries()).map(([group, items]) => {
      const showAll = Boolean(q) || Boolean(expandedGroups[group]);
      if (showAll || items.length <= 3) {
        return { group, visible: items, total: items.length, collapsedCount: 0, showAll };
      }
      const top = items.slice(0, 3);
      const selected = items.find((i) => i.id === value);
      if (selected && !top.some((i) => i.id === selected.id)) {
        top.push(selected);
      }
      return {
        group,
        visible: top,
        total: items.length,
        collapsedCount: Math.max(0, items.length - top.length),
        showAll: false,
      };
    });
  }, [options, trimmedQuery, expandedGroups, value]);

  const flatVisible = useMemo(
    () => grouped.flatMap((g) => g.visible),
    [grouped],
  );

  const canUseCustom =
    allowCustomValue &&
    trimmedQuery.length > 0 &&
    !options.some((o) => o.id.toLowerCase() === trimmedQuery.toLowerCase());

  useEffect(() => {
    if (!open) {
      setQuery("");
      setActiveIdx(0);
      return;
    }
    const onOutside = (e: MouseEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onOutside);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", onOutside);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  return (
    <div ref={wrapRef} style={{ position: "relative", width }}>
      <button
        type="button"
        className="zf-select"
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          gap: 6,
          cursor: "pointer",
          textAlign: "left",
        }}
        title={activeOption?.description || activeOption?.label || value}
      >
        <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
          {activeOption?.label || value}
        </span>
        <IconChevronDown size={13} />
      </button>

      {open && (
        <div
          role="listbox"
          className="zf-card"
          style={{
            position: "absolute",
            top: "calc(100% + 4px)",
            left: 0,
            zIndex: 430,
            width: "min(300px, 86vw)",
            padding: "0.45rem",
            display: "grid",
            gap: "0.35rem",
            background: "var(--surface-popup, var(--bg-surface))",
            color: "var(--text-primary)",
            borderColor: "var(--border-strong)",
            boxShadow: "var(--shadow-card)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 6, padding: "0 0.2rem", color: "var(--text-muted)" }}>
            <IconSearch size={13} />
            <input
              autoFocus
              className="zf-input"
              style={{ padding: "0.3rem 0.45rem", fontSize: "0.78rem", color: "var(--text-primary)" }}
              placeholder={searchPlaceholder}
              value={query}
              onChange={(e) => {
                setQuery(e.target.value);
                setActiveIdx(0);
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setActiveIdx((i) => Math.min(Math.max(0, flatVisible.length - 1), i + 1));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setActiveIdx((i) => Math.max(0, i - 1));
                } else if (e.key === "Enter") {
                  if (flatVisible[activeIdx]) {
                    e.preventDefault();
                    onChange(flatVisible[activeIdx].id);
                    setOpen(false);
                  } else if (canUseCustom) {
                    e.preventDefault();
                    onChange(trimmedQuery);
                    setOpen(false);
                  }
                }
              }}
            />
          </div>

          <div style={{ maxHeight: 280, overflowY: "auto", display: "grid", gap: "0.35rem" }}>
            {canUseCustom && (
              <button
                type="button"
                role="option"
                aria-selected={false}
                onClick={() => {
                  onChange(trimmedQuery);
                  setOpen(false);
                }}
                style={{
                  width: "100%",
                  textAlign: "left",
                  border: "1px dashed var(--border-strong)",
                  borderRadius: "var(--radius-sm)",
                  background: "var(--bg-subtle)",
                  color: "var(--text-primary)",
                  padding: "0.35rem 0.5rem",
                  cursor: "pointer",
                  fontSize: "0.78rem",
                }}
              >
                {customUseLabel}: <strong>{trimmedQuery}</strong>
              </button>
            )}
            {grouped.length === 0 && !canUseCustom && (
              <div style={{ fontSize: "0.76rem", color: "var(--text-muted)", padding: "0.5rem", textAlign: "center" }}>
                {noMatchLabel}
              </div>
            )}
            {grouped.map((g) => (
              <div key={g.group} style={{ display: "grid", gap: 2 }}>
                <div style={{ fontSize: "0.66rem", fontWeight: 600, color: "var(--text-muted)", padding: "0.15rem 0.4rem", textTransform: "uppercase" }}>
                  {g.group}
                </div>
                {g.visible.map((opt) => {
                  const idx = flatVisible.indexOf(opt);
                  const isSel = opt.id === value;
                  const isHi = idx === activeIdx;
                  return (
                    <button
                      key={`${g.group}:${opt.id}`}
                      type="button"
                      role="option"
                      aria-selected={isSel}
                      title={opt.description || opt.id}
                      onMouseEnter={() => setActiveIdx(idx)}
                      onClick={() => {
                        onChange(opt.id);
                        setOpen(false);
                      }}
                      style={{
                        width: "100%",
                        textAlign: "left",
                        border: isSel ? "1px solid var(--border-strong)" : "1px solid transparent",
                        borderRadius: "var(--radius-sm)",
                        background: isHi ? "var(--bg-hover)" : isSel ? "var(--bg-elevated)" : "transparent",
                        color: "var(--text-primary)",
                        padding: "0.35rem 0.5rem",
                        cursor: "pointer",
                        display: "grid",
                        gap: 1,
                        fontSize: "0.78rem",
                      }}
                    >
                      <span style={{ fontWeight: isSel ? 600 : 500 }}>{opt.label}</span>
                      {opt.description && (
                        <span style={{ fontSize: "0.68rem", color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {opt.description}
                        </span>
                      )}
                    </button>
                  );
                })}
                {(g.collapsedCount > 0 || (g.showAll && g.total > 3 && !trimmedQuery)) && (
                  <button
                    type="button"
                    className="zf-btn"
                    style={{ fontSize: "0.69rem", padding: "0.15rem 0.45rem", justifySelf: "start", marginLeft: 4 }}
                    onClick={() =>
                      setExpandedGroups((prev) => ({ ...prev, [g.group]: !prev[g.group] }))
                    }
                  >
                    {g.showAll ? collapseLabel : `${showAllLabel} (${g.total})`}
                  </button>
                )}
              </div>
            ))}
          </div>

          {onOpenSettings && (
            <button
              type="button"
              className="zf-btn"
              style={{
                width: "100%",
                justifyContent: "flex-start",
                fontSize: "0.73rem",
                padding: "0.3rem 0.5rem",
                borderTop: "1px solid var(--border-subtle)",
                marginTop: 2,
              }}
              onClick={() => {
                setOpen(false);
                onOpenSettings();
              }}
            >
              <IconSettings size={13} />
              <span>{settingsLabel}</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}
