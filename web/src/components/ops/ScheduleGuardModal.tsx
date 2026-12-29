import { useEffect, useState } from "react";
import { flowExtApi } from "../../api/clientExt";
import type { I18nDict } from "../../i18n/translations";
import type { ScheduleExtItem } from "../../types/flowExt";
import {
  dateTimeLocalToIso,
  isoToDateTimeLocal,
  isValidBareScriptName,
} from "../../utils/reliabilityHelpers";
import { IconX } from "../ui/Icons";
import { useUiFeedback } from "../ui/ToastProvider";

interface Props {
  dict: I18nDict;
  projectId: string;
  schedule: ScheduleExtItem;
  onClose: () => void;
  onUpdated: () => void;
}

/** 定时任务守卫配置弹窗：前置检测脚本、截止时间、熔断恢复与完成收口。 */
export function ScheduleGuardModal({ dict, projectId, schedule, onClose, onUpdated }: Props) {
  const ui = useUiFeedback();
  const [checkScript, setCheckScript] = useState(schedule.check_script || "");
  const [endsAtLocal, setEndsAtLocal] = useState(isoToDateTimeLocal(schedule.ends_at));
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    setCheckScript(schedule.check_script || "");
    setEndsAtLocal(isoToDateTimeLocal(schedule.ends_at));
  }, [schedule]);

  const scriptValid = isValidBareScriptName(checkScript);

  async function submitGuard(patch: { resume?: boolean; reset_backoff?: boolean }) {
    if (!scriptValid) {
      ui.error(dict.schedCheckScriptHint);
      return;
    }
    setSaving(true);
    try {
      await flowExtApi.updateScheduleGuard(projectId, schedule.id, {
        check_script: checkScript.trim() ? checkScript.trim() : null,
        ends_at: dateTimeLocalToIso(endsAtLocal),
        resume: patch.resume ?? false,
        reset_backoff: patch.reset_backoff ?? false,
      });
      ui.success(dict.schedGuardSaved);
      onUpdated();
      onClose();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  async function handleComplete() {
    const ok = await ui.confirm({
      title: dict.schedCompleteConfirmTitle,
      message: dict.schedCompleteConfirmMsg,
      danger: true,
    });
    if (!ok) return;
    setSaving(true);
    try {
      const res = await flowExtApi.completeSchedule(projectId, schedule.id);
      const msg = res.already_ended
        ? dict.schedAlreadyEnded
        : `${dict.schedCompletedMsg} (${dict.schedCancelledQueued}: ${res.cancelled_queued_runs})`;
      ui.success(msg);
      onUpdated();
      onClose();
    } catch (e) {
      ui.error(e instanceof Error ? e.message : String(e));
    } finally {
      setSaving(false);
    }
  }

  return (
    <div className="zf-modal-backdrop" onClick={onClose}>
      <div
        className="zf-card"
        style={{ width: "min(520px, 94vw)", display: "grid", gap: "0.75rem" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong>{dict.schedGuardTitle} · {schedule.name}</strong>
          <button className="zf-btn" onClick={onClose}><IconX size={13} /></button>
        </div>

        {(schedule.ended_at || schedule.paused_reason || (schedule.failure_streak ?? 0) > 0 || schedule.backoff_until) && (
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", fontSize: "0.76rem", background: "var(--bg-subtle)", padding: "0.5rem 0.65rem", borderRadius: 6 }}>
            {schedule.ended_at && (
              <span className="zf-badge" style={{ color: "var(--status-failed)", borderColor: "var(--status-failed)" }}>
                {dict.schedEndedBadge}: {schedule.end_reason || "ended"}
              </span>
            )}
            {(schedule.failure_streak ?? 0) > 0 && (
              <span className="zf-badge" style={{ color: "var(--status-warning)", borderColor: "var(--status-warning)" }}>
                {dict.schedStreakBadge}: {schedule.failure_streak}
              </span>
            )}
            {schedule.backoff_until && (
              <span className="zf-badge">
                {dict.schedBackoffBadge}: {new Date(schedule.backoff_until).toLocaleString()}
              </span>
            )}
            {schedule.paused_reason && (
              <span style={{ color: "var(--text-muted)" }}>{schedule.paused_reason}</span>
            )}
          </div>
        )}

        <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
          <span>{dict.schedCheckScriptLabel}</span>
          <input
            className="zf-input"
            placeholder="e.g. has_pending_jobs.sh"
            value={checkScript}
            onChange={(e) => setCheckScript(e.target.value)}
          />
          <span style={{ fontSize: "0.72rem", color: scriptValid ? "var(--text-muted)" : "var(--status-failed)" }}>
            {dict.schedCheckScriptHint}
          </span>
        </label>

        <label style={{ display: "grid", gap: 4, fontSize: "0.8rem" }}>
          <span>{dict.schedEndsAtLabel}</span>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              type="datetime-local"
              className="zf-input"
              style={{ flex: 1 }}
              value={endsAtLocal}
              onChange={(e) => setEndsAtLocal(e.target.value)}
            />
            {endsAtLocal && (
              <button className="zf-btn" onClick={() => setEndsAtLocal("")}>
                {dict.schedClearDate}
              </button>
            )}
          </div>
        </label>

        <div style={{ display: "flex", gap: 6, flexWrap: "wrap", justifyContent: "space-between", paddingTop: "0.35rem", borderTop: "1px solid var(--border-subtle)" }}>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            <button
              className="zf-btn"
              disabled={saving}
              onClick={() => void submitGuard({ reset_backoff: true })}
            >
              {dict.schedResetBackoffBtn}
            </button>
            <button
              className="zf-btn"
              disabled={saving}
              onClick={() => void submitGuard({ resume: true })}
            >
              {dict.schedResumeBtn}
            </button>
            {!schedule.ended_at && (
              <button
                className="zf-btn zf-btn-danger"
                disabled={saving}
                onClick={() => void handleComplete()}
              >
                {dict.schedCompleteBtn}
              </button>
            )}
          </div>
          <div style={{ display: "flex", gap: 6 }}>
            <button className="zf-btn" onClick={onClose}>{dict.cancel}</button>
            <button
              className="zf-btn zf-btn-primary"
              disabled={saving || !scriptValid}
              onClick={() => void submitGuard({})}
            >
              {dict.save}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
