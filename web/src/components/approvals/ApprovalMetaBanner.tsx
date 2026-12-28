import type { I18nDict } from "../../i18n/translations";
import type { ApprovalRecord } from "../../types/flow";
import type { ApprovalEvidenceSummary } from "../../types/flowExt";

export type ApprovalRiskLevel = "low" | "medium" | "high";

export function classifyApprovalRisk(
  app: ApprovalRecord,
  evidence?: ApprovalEvidenceSummary | null,
): ApprovalRiskLevel {
  const hasHighFinding = (evidence?.gate_findings ?? []).some((f) => {
    const s = (f.severity || "").toLowerCase();
    return s === "critical" || s === "high" || s === "error";
  });
  if (evidence?.turns_exhausted || evidence?.proof_status === "failed" || hasHighFinding) {
    return "high";
  }
  const branch = (evidence?.work_branch || "").toLowerCase();
  const prompt = (app.prompt || "").toLowerCase();
  if (
    evidence?.proof_status === "missing" ||
    branch === "main" ||
    branch === "master" ||
    prompt.includes("deploy") ||
    prompt.includes("merge") ||
    prompt.includes("发布") ||
    prompt.includes("合并")
  ) {
    return "medium";
  }
  return "low";
}

interface Props {
  dict: I18nDict;
  approval: ApprovalRecord;
  evidence?: ApprovalEvidenceSummary | null;
}

/** 审批风险等级、策略流转摘要与「No Proof, No Merge」证据提示条。 */
export function ApprovalMetaBanner({ dict, approval, evidence }: Props) {
  const risk = classifyApprovalRisk(approval, evidence);
  const riskLabel =
    risk === "high"
      ? dict.approvalRiskHigh
      : risk === "medium"
        ? dict.approvalRiskMedium
        : dict.approvalRiskLow;
  const riskColor =
    risk === "high"
      ? "var(--status-danger)"
      : risk === "medium"
        ? "var(--status-warning)"
        : "var(--status-success)";
  const proofStatus = evidence?.proof_status;

  return (
    <div style={{ display: "grid", gap: "0.4rem" }}>
      <div
        style={{
          display: "flex",
          gap: "0.45rem",
          flexWrap: "wrap",
          alignItems: "center",
          fontSize: "0.74rem",
        }}
      >
        <span
          className="zf-badge"
          style={{
            color: riskColor,
            borderColor: riskColor,
            fontSize: "0.69rem",
          }}
        >
          {riskLabel}
        </span>

        {proofStatus === "verified" && (
          <span
            className="zf-badge"
            style={{
              color: "var(--status-success)",
              borderColor: "var(--status-success)",
              fontSize: "0.69rem",
            }}
          >
            {dict.approvalProofVerified}
          </span>
        )}
        {proofStatus === "failed" && (
          <span
            className="zf-badge"
            style={{
              color: "var(--status-danger)",
              borderColor: "var(--status-danger)",
              fontSize: "0.69rem",
            }}
          >
            {dict.approvalProofFailed}
          </span>
        )}

        {(evidence?.next_on_approve?.length || evidence?.next_on_reject) && (
          <span style={{ color: "var(--text-muted)" }}>
            <strong>{dict.approvalPolicySummary}:</strong>{" "}
            {evidence?.next_on_approve?.length
              ? `${dict.approvalNextOnApprove} → ${evidence.next_on_approve.join(", ")}`
              : ""}
            {evidence?.next_on_approve?.length && evidence?.next_on_reject ? " · " : ""}
            {evidence?.next_on_reject
              ? `${dict.approvalNextOnReject} → ${evidence.next_on_reject}`
              : ""}
          </span>
        )}
      </div>

      {proofStatus === "missing" && (
        <div
          role="note"
          style={{
            padding: "0.45rem 0.65rem",
            borderRadius: "var(--radius-sm)",
            border: "1px solid var(--status-warning)",
            background: "var(--status-warning-soft)",
            color: "var(--status-warning)",
            fontSize: "0.76rem",
          }}
        >
          {dict.approvalProofMissing}
        </div>
      )}
    </div>
  );
}
