import { useState, type ChangeEvent } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type { WorkflowPackage, WorkflowPackageStageReport } from "../../types/flowExt";
import { parseWorkflowPackageJson } from "../../utils/reliabilityHelpers";
import { IconX } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  dict: I18nDict;
  projectId: string | null;
  onClose: () => void;
  onImported: (workflowId: string) => void;
}

/** `.ifpkg` 工作流包只读暂存预检与确认导入弹窗。 */
export function WorkflowPackageModal({ dict, projectId, onClose, onImported }: Props) {
  const ui = useUiFeedback();
  const [rawJson, setRawJson] = useState("");
  const [parsedPkg, setParsedPkg] = useState<WorkflowPackage | null>(null);
  const [stageReport, setStageReport] = useState<WorkflowPackageStageReport | null>(null);
  const [busy, setBusy] = useState(false);

  function handleFileUpload(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    const reader = new FileReader();
    reader.onload = () => {
      setRawJson(typeof reader.result === "string" ? reader.result : "");
      setParsedPkg(null);
      setStageReport(null);
    };
    reader.readAsText(file);
  }

  async function handleStage() {
    if (!projectId) {
      ui.error(dict.pkgNeedProject);
      return;
    }
    const pkg = parseWorkflowPackageJson(rawJson);
    if (!pkg) {
      ui.error(dict.pkgInvalidJson);
      return;
    }
    setBusy(true);
    try {
      const report = await flowExtApi.stageWorkflowPackage(projectId, pkg);
      setParsedPkg(pkg);
      setStageReport(report);
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleConfirmImport() {
    if (!projectId || !parsedPkg) return;
    setBusy(true);
    try {
      const resp = await flowExtApi.importWorkflowPackage(projectId, parsedPkg);
      ui.success(`${dict.pkgImportSuccess}: ${resp.workflow.name}`);
      onImported(resp.workflow.id);
      onClose();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="zf-modal-backdrop" onClick={onClose}>
      <div
        className="zf-card"
        style={{ width: "min(640px, 94vw)", maxHeight: "88vh", overflowY: "auto", display: "grid", gap: "0.75rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>{dict.pkgStageTitle}</strong>
          <button className="zf-btn" onClick={onClose}><IconX size={13} /></button>
        </div>
        <div style={{ fontSize: "0.8rem", color: "var(--text-muted)" }}>{dict.pkgStageHint}</div>

        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
          <label className="zf-btn" style={{ cursor: "pointer" }}>
            {dict.pkgUploadFile}
            <input type="file" accept=".json,.ifpkg" style={{ display: "none" }} onChange={handleFileUpload} />
          </label>
          <button
            className="zf-btn zf-btn-primary"
            disabled={busy || !rawJson.trim()}
            onClick={() => void handleStage()}
          >
            {dict.pkgPreviewBtn}
          </button>
        </div>

        <textarea
          className="zf-textarea"
          rows={7}
          placeholder={dict.pkgPastePlaceholder}
          style={{ fontFamily: "var(--font-mono)", fontSize: "0.75rem" }}
          value={rawJson}
          onChange={(e) => {
            setRawJson(e.target.value);
            setParsedPkg(null);
            setStageReport(null);
          }}
        />

        {stageReport && (
          <div style={{ padding: "0.75rem", borderRadius: 8, background: "var(--bg-subtle)", display: "grid", gap: "0.5rem", fontSize: "0.8rem" }}>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
              <strong>{stageReport.manifest.name}</strong>
              <code style={{ fontFamily: "var(--font-mono)" }}>{stageReport.manifest.workflow_key}</code>
              <span className="zf-badge">v{stageReport.manifest.format_version ?? stageReport.manifest.schema_version}</span>
              <span className="zf-badge" title={stageReport.manifest.sha256}>
                sha256:{stageReport.manifest.sha256.slice(0, 10)}
              </span>
            </div>

            <div>
              <strong>{dict.pkgNodesLabel} ({stageReport.node_count}):</strong>{" "}
              <span style={{ color: "var(--text-muted)", fontFamily: "var(--font-mono)", fontSize: "0.75rem" }}>
                {stageReport.node_ids.join(", ") || "—"}
              </span>
            </div>

            <div>
              <strong>{dict.pkgNeedsLinkLabel} ({stageReport.needs_link.length}):</strong>
              {stageReport.needs_link.length === 0 ? (
                <span style={{ color: "var(--text-muted)", marginLeft: 6 }}>{dict.pkgNoNeedsLink}</span>
              ) : (
                <ul style={{ margin: "4px 0 0 18px", padding: 0, color: "var(--text-muted)" }}>
                  {stageReport.needs_link.map((req, idx) => (
                    <li key={idx}>
                      <code>{req.kind}:{req.key}</code>
                      {req.node_id ? ` (${req.node_id})` : ""}
                    </li>
                  ))}
                </ul>
              )}
            </div>

            {stageReport.has_shell_or_http && (
              <div style={{ padding: "0.45rem 0.6rem", borderRadius: 6, border: "1px solid var(--status-warning)", color: "var(--status-warning)", fontSize: "0.78rem" }}>
                {dict.pkgHighRiskWarn}
              </div>
            )}

            {stageReport.schedules_paused_by_default && (
              <div style={{ fontSize: "0.75rem", color: "var(--text-muted)" }}>
                {dict.pkgSchedulesPausedNote}
              </div>
            )}
          </div>
        )}

        <div style={{ display: "flex", justifyContent: "flex-end", gap: 6 }}>
          <button className="zf-btn" onClick={onClose}>{dict.cancel}</button>
          <button
            className="zf-btn zf-btn-primary"
            disabled={busy || !stageReport || !parsedPkg}
            onClick={() => void handleConfirmImport()}
          >
            {dict.pkgConfirmImportBtn}
          </button>
        </div>
      </div>
    </div>
  );
}
