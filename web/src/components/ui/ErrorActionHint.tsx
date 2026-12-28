import type { I18nDict } from "../../i18n/translations";

interface Props {
  dict: I18nDict;
  errorText: string;
  failureReason?: string | null;
  onNavigateTab?: (tab: string) => void;
}

interface ActionSpec {
  targetTab: string;
  label: string;
}

function resolveAction(dict: I18nDict, raw: string): ActionSpec | null {
  const s = raw.toLowerCase();
  if (
    s.includes("sandbox") ||
    s.includes("docker") ||
    s.includes("container") ||
    s.includes("image") ||
    s.includes("沙盒") ||
    s.includes("镜像")
  ) {
    return { targetTab: "sandboxes", label: dict.errorActionGoSandboxes };
  }
  if (
    s.includes("credential") ||
    s.includes("secret") ||
    s.includes("api_key") ||
    s.includes("api key") ||
    s.includes("unauthorized") ||
    s.includes("401") ||
    s.includes("token") ||
    s.includes("凭据") ||
    s.includes("密钥")
  ) {
    return { targetTab: "admin", label: dict.errorActionGoVault };
  }
  if (
    s.includes("runner") ||
    s.includes("lease") ||
    s.includes("offline") ||
    s.includes("worker") ||
    s.includes("执行机")
  ) {
    return { targetTab: "ops", label: dict.errorActionGoOps };
  }
  if (
    s.includes("approval") ||
    s.includes("permission") ||
    s.includes("forbidden") ||
    s.includes("403") ||
    s.includes("审批") ||
    s.includes("权限")
  ) {
    return { targetTab: "approvals", label: dict.errorActionGoApprovals };
  }
  return null;
}

/** 报错一键修复跳转提示：将沙箱/凭据/Runner/权限阻断映射到对应管理页面。 */
export function ErrorActionHint({ dict, errorText, failureReason, onNavigateTab }: Props) {
  if (!onNavigateTab) return null;
  const spec = resolveAction(dict, `${failureReason ?? ""} ${errorText}`);
  if (!spec) return null;

  return (
    <div style={{ marginTop: 4 }}>
      <button
        type="button"
        className="zf-btn"
        style={{
          fontSize: "0.72rem",
          padding: "0.18rem 0.55rem",
          borderColor: "var(--border-strong)",
        }}
        onClick={() => onNavigateTab(spec.targetTab)}
      >
        {spec.label} →
      </button>
    </div>
  );
}
