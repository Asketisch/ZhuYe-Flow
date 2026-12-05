import { useEffect, useState } from "react";
import { flowApi } from "../api/client";
import type {
  WorkspaceDiffSummary,
  WorkspaceExecResult,
  WorkspaceFileContent,
  WorkspaceGitLogCommit,
  WorkspaceSearchHit,
  WorkspaceTreeEntry,
} from "../types/flow";

interface Props {
  kind: "run" | "sandbox";
  targetId: string;
}

export function WorkspacePane({ kind, targetId }: Props) {
  const [subTab, setSubTab] = useState<"files" | "diff" | "terminal">("files");
  const [entries, setEntries] = useState<WorkspaceTreeEntry[]>([]);
  const [selectedPath, setSelectedPath] = useState<string>("");
  const [fileContent, setFileContent] = useState<WorkspaceFileContent | null>(null);
  const [draftText, setDraftText] = useState<string>("");
  const [searchQuery, setSearchQuery] = useState<string>("");
  const [searchHits, setSearchHits] = useState<WorkspaceSearchHit[]>([]);
  const [newFilePath, setNewFilePath] = useState<string>("");

  const [diffSummary, setDiffSummary] = useState<WorkspaceDiffSummary | null>(null);
  const [gitLog, setGitLog] = useState<WorkspaceGitLogCommit[]>([]);

  const [cmdText, setCmdText] = useState<string>("git status && ls -la");
  const [execHistory, setExecHistory] = useState<Array<{ cmd: string; res: WorkspaceExecResult }>>([]);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  async function refreshTree() {
    setErr(null);
    setBusy(true);
    try {
      const res = kind === "run" ? await flowApi.runWsTree(targetId) : await flowApi.sbxWsTree(targetId);
      setEntries(res.entries || []);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function openFile(path: string) {
    setErr(null);
    setSelectedPath(path);
    try {
      const res =
        kind === "run" ? await flowApi.runWsReadFile(targetId, path) : await flowApi.sbxWsReadFile(targetId, path);
      setFileContent(res);
      setDraftText(res.content || "");
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
  }

  async function saveCurrentFile() {
    if (!selectedPath) return;
    setErr(null);
    setBusy(true);
    try {
      const expected = fileContent?.sha256 || "missing";
      const res =
        kind === "run"
          ? await flowApi.runWsWriteFile(targetId, selectedPath, draftText, expected)
          : await flowApi.sbxWsWriteFile(targetId, selectedPath, draftText, expected);
      setFileContent((prev) =>
        prev
          ? { ...prev, sha256: res.sha256, content: draftText, size_bytes: draftText.length }
          : { path: selectedPath, sha256: res.sha256, size_bytes: draftText.length, is_text: true, content: draftText },
      );
      await refreshTree();
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function createNewFile() {
    const p = newFilePath.trim();
    if (!p) return;
    setErr(null);
    setBusy(true);
    try {
      const res =
        kind === "run"
          ? await flowApi.runWsWriteFile(targetId, p, "", "missing")
          : await flowApi.sbxWsWriteFile(targetId, p, "", "missing");
      setNewFilePath("");
      await refreshTree();
      setSelectedPath(p);
      setFileContent({ path: p, sha256: res.sha256, size_bytes: 0, is_text: true, content: "" });
      setDraftText("");
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function runSearch() {
    if (!searchQuery.trim() || kind !== "run") return;
    setErr(null);
    try {
      const res = await flowApi.runWsSearch(targetId, searchQuery.trim());
      setSearchHits(res.hits || []);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
  }

  async function loadDiffAndLog() {
    setErr(null);
    setBusy(true);
    try {
      const d = kind === "run" ? await flowApi.runWsDiff(targetId) : await flowApi.sbxWsDiff(targetId);
      setDiffSummary(d);
      if (kind === "run") {
        const l = await flowApi.runWsGitLog(targetId).catch(() => ({ commits: [] }));
        setGitLog(l.commits || []);
      }
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function execCommand() {
    if (!cmdText.trim()) return;
    setErr(null);
    setBusy(true);
    try {
      const cmd = cmdText.trim();
      const res =
        kind === "run" ? await flowApi.runWsExec(targetId, cmd, 60) : await flowApi.sbxWsExec(targetId, cmd, 60);
      setExecHistory((prev) => [{ cmd, res }, ...prev.slice(0, 15)]);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    setSelectedPath("");
    setFileContent(null);
    setDiffSummary(null);
    setSearchHits([]);
    setExecHistory([]);
    void refreshTree();
  }, [kind, targetId]);

  return (
    <div style={{ display: "grid", gap: "0.65rem" }}>
      <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", alignItems: "center", justifyContent: "space-between" }}>
        <div style={{ display: "flex", gap: "0.45rem" }}>
          <button className={`zf-btn ${subTab === "files" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("files")}>
            文件浏览器 ({entries.length})
          </button>
          <button
            className={`zf-btn ${subTab === "diff" ? "zf-btn-primary" : ""}`}
            onClick={() => {
              setSubTab("diff");
              void loadDiffAndLog();
            }}
          >
            Git Diff & 提交历史
          </button>
          <button className={`zf-btn ${subTab === "terminal" ? "zf-btn-primary" : ""}`} onClick={() => setSubTab("terminal")}>
            沙箱终端 (exec)
          </button>
        </div>
        <button className="zf-btn" disabled={busy} onClick={() => (subTab === "diff" ? void loadDiffAndLog() : void refreshTree())}>
          {busy ? "执行中..." : "刷新"}
        </button>
      </div>

      {err && <div style={{ color: "var(--status-danger)", fontSize: "0.82rem" }}>{err}</div>}

      {subTab === "files" && (
        <div style={{ display: "grid", gridTemplateColumns: "290px 1fr", gap: "0.75rem", minHeight: 360 }}>
          <div style={{ border: "1px solid var(--border-subtle)", borderRadius: "var(--radius-md)", padding: "0.55rem", display: "grid", gap: "0.45rem", alignContent: "start", maxHeight: 460, overflowY: "auto" }}>
            {kind === "run" && (
              <div style={{ display: "flex", gap: 4 }}>
                <input
                  className="zf-input"
                  style={{ fontSize: "0.76rem", padding: "0.3rem 0.45rem" }}
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && void runSearch()}
                  placeholder="文本搜索..."
                />
                <button className="zf-btn" style={{ padding: "0.3rem 0.55rem", fontSize: "0.76rem" }} onClick={runSearch}>搜</button>
              </div>
            )}
            <div style={{ display: "flex", gap: 4 }}>
              <input
                className="zf-input"
                style={{ fontSize: "0.76rem", padding: "0.3rem 0.45rem" }}
                value={newFilePath}
                onChange={(e) => setNewFilePath(e.target.value)}
                placeholder="新建路径 e.g. notes.md"
              />
              <button className="zf-btn" style={{ padding: "0.3rem 0.55rem", fontSize: "0.76rem" }} onClick={createNewFile}>+</button>
            </div>
            {searchHits.length > 0 && (
              <div style={{ borderBottom: "1px solid var(--border-subtle)", paddingBottom: 6, fontSize: "0.74rem" }}>
                <div style={{ color: "var(--accent-amber)", fontWeight: 600 }}>搜索命中 ({searchHits.length})</div>
                {searchHits.slice(0, 20).map((h, i) => (
                  <div
                    key={i}
                    style={{ cursor: "pointer", padding: "2px 0", color: "var(--text-muted)" }}
                    onClick={() => void openFile(h.path)}
                  >
                    {h.path}:{h.line} — {h.snippet}
                  </div>
                ))}
              </div>
            )}
            {entries
              .filter((e) => e.kind === "file")
              .map((entry) => (
                <button
                  key={entry.path}
                  className={`zf-btn ${selectedPath === entry.path ? "zf-btn-primary" : ""}`}
                  style={{ justifyContent: "space-between", display: "flex", fontSize: "0.76rem", padding: "0.28rem 0.45rem", textAlign: "left" }}
                  onClick={() => void openFile(entry.path)}
                >
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{entry.path}</span>
                  <span style={{ color: "var(--text-muted)", fontSize: "0.7rem" }}>{entry.size_bytes}B</span>
                </button>
              ))}
          </div>

          <div style={{ border: "1px solid var(--border-subtle)", borderRadius: "var(--radius-md)", padding: "0.65rem", display: "grid", gap: "0.5rem", alignContent: "start" }}>
            {selectedPath ? (
              <>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8 }}>
                  <div style={{ fontSize: "0.82rem" }}>
                    <strong>{selectedPath}</strong>{" "}
                    {fileContent && <span style={{ color: "var(--text-muted)" }}>sha256: {fileContent.sha256.slice(0, 12)}</span>}
                  </div>
                  {fileContent?.is_text && (
                    <button className="zf-btn zf-btn-primary" disabled={busy} onClick={saveCurrentFile}>
                      乐观锁保存文件
                    </button>
                  )}
                </div>
                {fileContent?.is_text ? (
                  <textarea
                    className="zf-textarea"
                    style={{ fontFamily: "ui-monospace, SFMono-Regular, monospace", fontSize: "0.78rem", minHeight: 380 }}
                    value={draftText}
                    onChange={(e) => setDraftText(e.target.value)}
                  />
                ) : (
                  <div style={{ fontSize: "0.82rem", color: "var(--text-muted)" }}>二进制或空文件，暂不支持在线文本编辑。</div>
                )}
              </>
            ) : (
              <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>请从左侧选择工作区文件进行查看或编辑。</div>
            )}
          </div>
        </div>
      )}

      {subTab === "diff" && (
        <div style={{ display: "grid", gap: "0.65rem" }}>
          {!diffSummary?.is_git_repo ? (
            <div style={{ fontSize: "0.84rem", color: "var(--text-muted)" }}>当前工作区尚未初始化 Git 仓库。</div>
          ) : (
            <>
              <div style={{ display: "flex", gap: "0.45rem", flexWrap: "wrap", fontSize: "0.8rem" }}>
                <span className="zf-badge">branch: {diffSummary.branch || "-"}</span>
                {diffSummary.base_branch && <span className="zf-badge">base: {diffSummary.base_branch} (ahead {diffSummary.ahead_count})</span>}
                {diffSummary.head_sha && <span className="zf-badge">HEAD: {diffSummary.head_sha.slice(0, 10)}</span>}
                <span className="zf-badge">变更文件: {diffSummary.changes.length}</span>
              </div>
              {diffSummary.changes.length > 0 && (
                <div style={{ display: "flex", gap: "0.35rem", flexWrap: "wrap" }}>
                  {diffSummary.changes.map((c, i) => (
                    <span key={i} className="zf-badge" style={{ fontFamily: "ui-monospace, monospace" }}>
                      {c.index_status}{c.worktree_status} {c.path}
                    </span>
                  ))}
                </div>
              )}
              <pre
                style={{
                  background: "var(--bg-canvas)",
                  border: "1px solid var(--border-subtle)",
                  borderRadius: "var(--radius-md)",
                  padding: "0.65rem",
                  maxHeight: 320,
                  overflow: "auto",
                  fontSize: "0.75rem",
                  margin: 0,
                }}
              >
                {diffSummary.unified_diff || "当前工作区与基准分支无代码差异。"}
              </pre>
              {gitLog.length > 0 && (
                <div style={{ display: "grid", gap: "0.3rem", fontSize: "0.78rem" }}>
                  <strong>近期 Commit 历史</strong>
                  {gitLog.map((c) => (
                    <div key={c.sha} style={{ padding: "0.25rem 0.45rem", borderBottom: "1px solid var(--border-subtle)" }}>
                      <code>{c.sha.slice(0, 8)}</code> · <strong>{c.subject}</strong>{" "}
                      <span style={{ color: "var(--text-muted)" }}>({c.author}, {c.date.slice(0, 19)})</span>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      )}

      {subTab === "terminal" && (
        <div style={{ display: "grid", gap: "0.65rem" }}>
          <div style={{ display: "flex", gap: "0.5rem" }}>
            <input
              className="zf-input"
              style={{ fontFamily: "ui-monospace, SFMono-Regular, monospace" }}
              value={cmdText}
              onChange={(e) => setCmdText(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && void execCommand()}
              placeholder="输入沙箱内命令，例如 cargo test / git status"
            />
            <button className="zf-btn zf-btn-primary" disabled={busy} onClick={execCommand}>
              执行命令
            </button>
          </div>
          {execHistory.map((item, idx) => (
            <div key={idx} style={{ border: "1px solid var(--border-subtle)", borderRadius: "var(--radius-md)", padding: "0.55rem", background: "var(--bg-canvas)", fontSize: "0.78rem" }}>
              <div style={{ display: "flex", justifyContent: "space-between", marginBottom: 4 }}>
                <code>$ {item.cmd}</code>
                <span className="zf-badge" style={{ color: item.res.exit_code === 0 ? "var(--status-success)" : "var(--status-danger)" }}>
                  exit {item.res.exit_code} · {item.res.duration_ms}ms
                </span>
              </div>
              {item.res.stdout && <pre style={{ margin: 0, whiteSpace: "pre-wrap" }}>{item.res.stdout}</pre>}
              {item.res.stderr && <pre style={{ margin: "4px 0 0", whiteSpace: "pre-wrap", color: "var(--status-danger)" }}>{item.res.stderr}</pre>}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
