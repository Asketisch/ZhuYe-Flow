import { useEffect, useMemo, useState } from "react";
import { flowApi } from "../api/client";
import type {
  WorkspaceDiffSummary,
  WorkspaceExecResult,
  WorkspaceFileContent,
  WorkspaceGitLogCommit,
  WorkspaceSearchHit,
  WorkspaceTreeEntry,
} from "../types/flow";
import { DiffViewer } from "./ui/DiffViewer";
import type { ReviewCommentItem } from "../utils/reviewComments";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconDownload,
  IconFile,
  IconFolder,
  IconRefresh,
  IconSearch,
  IconTerminal,
} from "./ui/Icons";
import { useUiFeedback } from "./ui/ToastProvider";

interface Props {
  kind: "run" | "sandbox";
  targetId: string;
  reviewComments?: ReviewCommentItem[];
  onAddReviewComment?: (item: Omit<ReviewCommentItem, "id">) => void;
  onRemoveReviewComment?: (id: string) => void;
  onClearReviewComments?: () => void;
}

interface TreeNode {
  name: string;
  path: string;
  isDir: boolean;
  sizeBytes: number;
  children: TreeNode[];
}

function buildFileTree(entries: WorkspaceTreeEntry[]): TreeNode[] {
  const root: TreeNode = { name: "", path: "", isDir: true, sizeBytes: 0, children: [] };
  const dirMap = new Map<string, TreeNode>([["", root]]);

  const sorted = [...entries].sort((a, b) => {
    if (a.kind !== b.kind) return a.kind === "dir" ? -1 : 1;
    return a.path.localeCompare(b.path);
  });

  const ensureDir = (dirPath: string): TreeNode => {
    const existing = dirMap.get(dirPath);
    if (existing) return existing;
    const idx = dirPath.lastIndexOf("/");
    const parentPath = idx === -1 ? "" : dirPath.slice(0, idx);
    const name = idx === -1 ? dirPath : dirPath.slice(idx + 1);
    const parent = ensureDir(parentPath);
    const node: TreeNode = { name, path: dirPath, isDir: true, sizeBytes: 0, children: [] };
    parent.children.push(node);
    dirMap.set(dirPath, node);
    return node;
  };

  for (const e of sorted) {
    if (e.kind === "dir") {
      ensureDir(e.path);
    } else {
      const idx = e.path.lastIndexOf("/");
      const parentPath = idx === -1 ? "" : e.path.slice(0, idx);
      const name = idx === -1 ? e.path : e.path.slice(idx + 1);
      const parent = ensureDir(parentPath);
      parent.children.push({
        name,
        path: e.path,
        isDir: false,
        sizeBytes: e.size_bytes,
        children: [],
      });
    }
  }
  return root.children;
}

const TERM_PRESETS = ["git status", "ls -la", "git diff --stat", "pwd"];

export function WorkspacePane({
  kind,
  targetId,
  reviewComments = [],
  onAddReviewComment,
  onRemoveReviewComment,
  onClearReviewComments,
}: Props) {
  const ui = useUiFeedback();
  const [subTab, setSubTab] = useState<"files" | "diff" | "terminal">("files");
  const [entries, setEntries] = useState<WorkspaceTreeEntry[]>([]);
  const [treeFilter, setTreeFilter] = useState("");
  const [collapsedDirs, setCollapsedDirs] = useState<Record<string, boolean>>({});

  const [selectedFile, setSelectedFile] = useState<WorkspaceFileContent | null>(null);
  const [draftText, setDraftText] = useState("");
  const [newFilePath, setNewFilePath] = useState("");

  const [searchQ, setSearchQ] = useState("");
  const [hits, setHits] = useState<WorkspaceSearchHit[]>([]);

  const [diffSummary, setDiffSummary] = useState<WorkspaceDiffSummary | null>(null);
  const [commits, setCommits] = useState<WorkspaceGitLogCommit[]>([]);

  const [cmdInput, setCmdInput] = useState("git status");
  const [cmdHistory, setCmdHistory] = useState<string[]>([]);
  const [histCursor, setHistCursor] = useState(-1);
  const [execRuns, setExecRuns] = useState<Array<{ cmd: string; res: WorkspaceExecResult }>>([]);
  const [busy, setBusy] = useState(false);

  const isDirty = Boolean(selectedFile && draftText !== selectedFile.content);

  async function refreshTree() {
    setBusy(true);
    try {
      const res =
        kind === "run" ? await flowApi.runWsTree(targetId) : await flowApi.sbxWsTree(targetId);
      setEntries(res.entries || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function openFile(path: string) {
    setBusy(true);
    try {
      const res =
        kind === "run"
          ? await flowApi.runWsReadFile(targetId, path)
          : await flowApi.sbxWsReadFile(targetId, path);
      setSelectedFile(res);
      setDraftText(res.content);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function saveFile() {
    if (!selectedFile) return;
    setBusy(true);
    try {
      const res =
        kind === "run"
          ? await flowApi.runWsWriteFile(targetId, selectedFile.path, draftText, selectedFile.sha256)
          : await flowApi.sbxWsWriteFile(targetId, selectedFile.path, draftText, selectedFile.sha256);
      const byteLen = new TextEncoder().encode(draftText).length;
      setSelectedFile({ ...selectedFile, content: draftText, sha256: res.sha256, size_bytes: byteLen });
      ui.success(`已保存 ${res.path} (${res.sha256.slice(0, 8)})`);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function createNewFile() {
    const clean = newFilePath.trim();
    if (!clean) return;
    setBusy(true);
    try {
      await (kind === "run"
        ? flowApi.runWsWriteFile(targetId, clean, "", "missing")
        : flowApi.sbxWsWriteFile(targetId, clean, "", "missing"));
      setNewFilePath("");
      await refreshTree();
      await openFile(clean);
      ui.success(`已创建文件 ${clean}`);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function runSearch() {
    if (!searchQ.trim()) return;
    setBusy(true);
    try {
      const res =
        kind === "run"
          ? await flowApi.runWsSearch(targetId, searchQ.trim())
          : await flowApi.sbxWsSearch(targetId, searchQ.trim());
      setHits(res.hits || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function refreshDiff() {
    setBusy(true);
    try {
      const [d, logRes] = await Promise.all([
        kind === "run" ? flowApi.runWsDiff(targetId) : flowApi.sbxWsDiff(targetId),
        kind === "run" ? flowApi.runWsGitLog(targetId) : flowApi.sbxWsGitLog(targetId),
      ]);
      setDiffSummary(d);
      setCommits(logRes.commits || []);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function runTerminal(overrideCmd?: string) {
    const cmd = (overrideCmd ?? cmdInput).trim();
    if (!cmd) return;
    setBusy(true);
    try {
      const res =
        kind === "run"
          ? await flowApi.runWsExec(targetId, cmd, 60)
          : await flowApi.sbxWsExec(targetId, cmd, 60);
      setExecRuns((prev) => [{ cmd, res }, ...prev.slice(0, 14)]);
      setCmdHistory((prev) => [cmd, ...prev.filter((c) => c !== cmd).slice(0, 19)]);
      setHistCursor(-1);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  function downloadSelectedFile() {
    if (!selectedFile) return;
    const blob = new Blob([draftText], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = selectedFile.path.split("/").pop() || "file.txt";
    a.click();
    URL.revokeObjectURL(url);
  }

  useEffect(() => {
    setSelectedFile(null);
    setDiffSummary(null);
    setCommits([]);
    setHits([]);
    setExecRuns([]);
    void refreshTree();
  }, [targetId, kind]);

  const treeNodes = useMemo(() => {
    const q = treeFilter.trim().toLowerCase();
    const filtered = q
      ? entries.filter((e) => e.path.toLowerCase().includes(q))
      : entries;
    return buildFileTree(filtered);
  }, [entries, treeFilter]);

  function renderTree(nodes: TreeNode[], depth = 0): React.ReactNode {
    return nodes.map((n) => {
      if (n.isDir) {
        const closed = Boolean(collapsedDirs[n.path]) && !treeFilter.trim();
        return (
          <div key={`dir-${n.path}`}>
            <button
              className="zf-btn"
              style={{
                width: "100%",
                justifyContent: "flex-start",
                padding: "0.24rem 0.45rem",
                paddingLeft: `${0.45 + depth * 0.7}rem`,
                fontSize: "0.78rem",
                background: "transparent",
                borderColor: "transparent",
                color: "var(--text-muted)",
              }}
              onClick={() => setCollapsedDirs((p) => ({ ...p, [n.path]: !closed }))}
            >
              {closed ? <IconChevronRight size={12} /> : <IconChevronDown size={12} />}
              <IconFolder size={13} />
              <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{n.name}</span>
            </button>
            {!closed && renderTree(n.children, depth + 1)}
          </div>
        );
      }
      const active = selectedFile?.path === n.path;
      return (
        <button
          key={`file-${n.path}`}
          className={`zf-btn ${active ? "zf-btn-primary" : ""}`}
          style={{
            width: "100%",
            justifyContent: "flex-start",
            padding: "0.24rem 0.45rem",
            paddingLeft: `${0.85 + depth * 0.7}rem`,
            fontSize: "0.77rem",
            background: active ? undefined : "transparent",
            borderColor: active ? undefined : "transparent",
          }}
          onClick={() => void openFile(n.path)}
          title={n.path}
        >
          <IconFile size={12} />
          <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{n.name}</span>
        </button>
      );
    });
  }

  return (
    <div style={{ display: "grid", gap: "0.75rem" }}>
      <div style={{ display: "flex", gap: "0.5rem", alignItems: "center", flexWrap: "wrap" }}>
        <button
          className={`zf-btn ${subTab === "files" ? "zf-btn-primary" : ""}`}
          onClick={() => setSubTab("files")}
        >
          <IconFolder size={14} /> 文件与代码搜索
        </button>
        <button
          className={`zf-btn ${subTab === "diff" ? "zf-btn-primary" : ""}`}
          onClick={() => {
            setSubTab("diff");
            void refreshDiff();
          }}
        >
          Git 变更 Diff & Log
        </button>
        <button
          className={`zf-btn ${subTab === "terminal" ? "zf-btn-primary" : ""}`}
          onClick={() => setSubTab("terminal")}
        >
          <IconTerminal size={14} /> 沙箱终端 Exec
        </button>
        <button className="zf-btn" onClick={() => void refreshTree()} disabled={busy}>
          <IconRefresh size={13} /> {busy ? "执行中..." : "刷新"}
        </button>
      </div>

      {subTab === "files" && (
        <div style={{ display: "grid", gap: "0.7rem" }}>
          <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap" }}>
            <div style={{ display: "flex", gap: 4, flex: "1 1 240px" }}>
              <input
                className="zf-input"
                placeholder="全文检索工作区内容 (Enter)..."
                value={searchQ}
                onChange={(e) => setSearchQ(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void runSearch();
                }}
              />
              <button className="zf-btn" onClick={() => void runSearch()}>
                <IconSearch size={13} /> 搜索
              </button>
            </div>
            <div style={{ display: "flex", gap: 4, flex: "1 1 220px" }}>
              <input
                className="zf-input"
                placeholder="新建文件路径 (e.g. docs/note.md)..."
                value={newFilePath}
                onChange={(e) => setNewFilePath(e.target.value)}
              />
              <button className="zf-btn" onClick={() => void createNewFile()}>
                + 新建
              </button>
            </div>
          </div>

          {hits.length > 0 && (
            <div className="zf-card" style={{ maxHeight: 170, overflowY: "auto", padding: "0.55rem 0.75rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.78rem", color: "var(--text-muted)", marginBottom: 4 }}>
                <span>命中 {hits.length} 条</span>
                <button className="zf-btn" style={{ padding: "0.1rem 0.45rem", fontSize: 11 }} onClick={() => setHits([])}>
                  清除
                </button>
              </div>
              {hits.map((h, idx) => (
                <div
                  key={`${h.path}-${h.line}-${idx}`}
                  style={{ fontSize: "0.78rem", cursor: "pointer", padding: "0.2rem 0", display: "flex", gap: 8 }}
                  onClick={() => void openFile(h.path)}
                >
                  <code style={{ color: "var(--accent-amber)", fontFamily: "var(--font-mono)" }}>
                    {h.path}:{h.line}
                  </code>
                  <span style={{ color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    {h.snippet}
                  </span>
                </div>
              ))}
            </div>
          )}

          <div style={{ display: "grid", gridTemplateColumns: "250px 1fr", gap: "0.75rem" }}>
            <div
              className="zf-card"
              style={{ maxHeight: 450, overflowY: "auto", padding: "0.55rem", display: "grid", gap: "0.25rem", alignContent: "start" }}
            >
              <input
                className="zf-input"
                style={{ fontSize: "0.76rem", padding: "0.3rem 0.5rem", marginBottom: 4 }}
                placeholder="过滤文件名..."
                value={treeFilter}
                onChange={(e) => setTreeFilter(e.target.value)}
              />
              {entries.length === 0 ? (
                <span style={{ fontSize: "0.8rem", color: "var(--text-muted)", padding: 8 }}>目录为空或已归档</span>
              ) : (
                renderTree(treeNodes)
              )}
            </div>

            <div className="zf-card" style={{ display: "grid", gap: "0.5rem", alignContent: "start" }}>
              {selectedFile ? (
                <>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                      <code style={{ fontFamily: "var(--font-mono)", fontSize: "0.84rem" }}>{selectedFile.path}</code>
                      {isDirty && (
                        <span className="zf-badge" style={{ borderColor: "var(--status-warning)", color: "var(--status-warning)" }}>
                          ● 未保存
                        </span>
                      )}
                      <span className="zf-badge">{draftText.split("\n").length} 行</span>
                      <span className="zf-badge">{selectedFile.size_bytes} B</span>
                    </div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <button className="zf-btn" onClick={downloadSelectedFile} title="Download">
                        <IconDownload size={13} />
                      </button>
                      <button
                        className="zf-btn zf-btn-primary"
                        disabled={!selectedFile.is_text || busy || !isDirty}
                        onClick={() => void saveFile()}
                      >
                        <IconCheck size={13} /> 保存 (⌘S)
                      </button>
                    </div>
                  </div>
                  {selectedFile.is_text ? (
                    <textarea
                      className="zf-textarea"
                      rows={18}
                      style={{ fontFamily: "var(--font-mono)", fontSize: "0.8rem", lineHeight: 1.5 }}
                      value={draftText}
                      onChange={(e) => setDraftText(e.target.value)}
                      onKeyDown={(e) => {
                        if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
                          e.preventDefault();
                          if (isDirty) void saveFile();
                        }
                      }}
                    />
                  ) : (
                    <div style={{ fontSize: "0.82rem", color: "var(--text-muted)", padding: 12 }}>
                      二进制文件（共 {selectedFile.size_bytes} 字节），暂不支持文本在线编辑。
                    </div>
                  )}
                </>
              ) : (
                <div style={{ fontSize: "0.85rem", color: "var(--text-muted)", padding: "2rem 1rem", textAlign: "center" }}>
                  从左侧目录树选择文件以查看或在线编辑（支持 ⌘S / Ctrl+S 保存）。
                </div>
              )}
            </div>
          </div>
        </div>
      )}

      {subTab === "diff" && diffSummary && (
        <div style={{ display: "grid", gap: "0.75rem" }}>
          <div className="zf-card" style={{ display: "grid", gap: "0.5rem" }}>
            <div style={{ display: "flex", gap: "0.5rem", flexWrap: "wrap", alignItems: "center" }}>
              <span className="zf-badge">分支: {diffSummary.branch || "-"}</span>
              <span className="zf-badge">HEAD: {diffSummary.head_sha?.slice(0, 8) || "-"}</span>
              <span className="zf-badge">Ahead: {diffSummary.ahead_count}</span>
              <span className="zf-badge">变更文件: {diffSummary.changes.length}</span>
            </div>
            {diffSummary.changes.length > 0 && (
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                {diffSummary.changes.map((c) => (
                  <span key={c.path} className="zf-badge" style={{ fontFamily: "var(--font-mono)" }}>
                    {c.index_status}{c.worktree_status} {c.path}
                  </span>
                ))}
              </div>
            )}
            {reviewComments.length > 0 && (
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  padding: "0.4rem 0.65rem",
                  borderRadius: 6,
                  background: "var(--bg-subtle)",
                  border: "1px solid var(--accent-amber)",
                  fontSize: "0.78rem",
                  gap: 8,
                  flexWrap: "wrap",
                }}
              >
                <span>
                  已收集 <strong>{reviewComments.length}</strong> 条行级审查批注（可直接切到审批卡片 / 节点 Steering / 回跳弹窗一键附带发送）
                </span>
                {onClearReviewComments && (
                  <button
                    type="button"
                    className="zf-btn"
                    style={{ fontSize: "0.72rem", padding: "0.14rem 0.5rem" }}
                    onClick={onClearReviewComments}
                  >
                    清空批注
                  </button>
                )}
              </div>
            )}
            <DiffViewer
              diffText={diffSummary.unified_diff}
              emptyLabel="当前工作区干净（无未提交 Diff）。"
              comments={reviewComments}
              onAddComment={onAddReviewComment}
              onRemoveComment={onRemoveReviewComment}
            />
          </div>
          {commits.length > 0 && (
            <div className="zf-card">
              <strong style={{ fontSize: "0.85rem" }}>最近 Git 提交</strong>
              <ul style={{ margin: "0.45rem 0 0", paddingLeft: "1.1rem", fontSize: "0.8rem", display: "grid", gap: 4 }}>
                {commits.map((c) => (
                  <li key={c.sha}>
                    <code style={{ fontFamily: "var(--font-mono)", color: "var(--accent-amber)" }}>
                      {c.sha.slice(0, 8)}
                    </code>{" "}
                    {c.subject}{" "}
                    <span style={{ color: "var(--text-muted)" }}>({c.author})</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      )}

      {subTab === "terminal" && (
        <div className="zf-card" style={{ display: "grid", gap: "0.6rem" }}>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            {TERM_PRESETS.map((p) => (
              <button
                key={p}
                className="zf-btn"
                style={{ padding: "0.22rem 0.55rem", fontSize: "0.75rem", fontFamily: "var(--font-mono)" }}
                onClick={() => {
                  setCmdInput(p);
                  void runTerminal(p);
                }}
              >
                $ {p}
              </button>
            ))}
            {execRuns.length > 0 && (
              <button
                className="zf-btn"
                style={{ padding: "0.22rem 0.55rem", fontSize: "0.75rem", marginLeft: "auto" }}
                onClick={() => setExecRuns([])}
              >
                清屏
              </button>
            )}
          </div>
          <div style={{ display: "flex", gap: "0.5rem" }}>
            <input
              className="zf-input"
              style={{ fontFamily: "var(--font-mono)" }}
              placeholder="输入 shell 命令 (Enter 执行，↑↓ 历史命令)..."
              value={cmdInput}
              onChange={(e) => setCmdInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") {
                  void runTerminal();
                } else if (e.key === "ArrowUp" && cmdHistory.length > 0) {
                  e.preventDefault();
                  const nextIdx = Math.min(cmdHistory.length - 1, histCursor + 1);
                  setHistCursor(nextIdx);
                  setCmdInput(cmdHistory[nextIdx]);
                } else if (e.key === "ArrowDown" && histCursor >= 0) {
                  e.preventDefault();
                  const nextIdx = histCursor - 1;
                  setHistCursor(nextIdx);
                  setCmdInput(nextIdx < 0 ? "" : cmdHistory[nextIdx]);
                }
              }}
            />
            <button className="zf-btn zf-btn-primary" disabled={busy} onClick={() => void runTerminal()}>
              执行
            </button>
          </div>
          {execRuns.map((item, idx) => (
            <div
              key={idx}
              style={{
                border: "1px solid var(--border-subtle)",
                borderRadius: 6,
                padding: "0.55rem 0.7rem",
                background: "var(--bg-canvas)",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "0.77rem", color: "var(--text-muted)", marginBottom: 4 }}>
                <code style={{ fontFamily: "var(--font-mono)", color: "var(--text-primary)" }}>$ {item.cmd}</code>
                <span style={{ color: item.res.exit_code === 0 ? "var(--status-success)" : "var(--status-danger)" }}>
                  exit {item.res.exit_code} · {item.res.duration_ms}ms
                </span>
              </div>
              {item.res.stdout && (
                <pre style={{ margin: 0, fontSize: "0.78rem", whiteSpace: "pre-wrap", fontFamily: "var(--font-mono)" }}>
                  {item.res.stdout}
                </pre>
              )}
              {item.res.stderr && (
                <pre style={{ margin: "4px 0 0", fontSize: "0.78rem", color: "var(--status-danger)", whiteSpace: "pre-wrap", fontFamily: "var(--font-mono)" }}>
                  {item.res.stderr}
                </pre>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
