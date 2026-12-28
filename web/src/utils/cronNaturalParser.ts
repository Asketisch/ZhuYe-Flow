export interface ParsedNaturalSchedule {
  cron: string;
  summary: string;
}

/**
 * 轻量离线自然语言 Cron 解析器（零 LLM 依赖）。
 * 支持常见中英文句式：每个工作日 09:30 / 每天 22:00 / 每 2 小时 / every 30 minutes / weekdays at 9am。
 */
export function parseNaturalSchedule(raw: string): ParsedNaturalSchedule | null {
  const s = raw.trim().toLowerCase();
  if (!s) return null;

  const everyMin = /(?:每|every)\s*(\d{1,2})\s*(?:分钟|分|min|minutes?)/.exec(s);
  if (everyMin) {
    const n = Math.max(1, Math.min(59, Number(everyMin[1])));
    return { cron: `*/${n} * * * *`, summary: `每 ${n} 分钟执行一次` };
  }

  const everyHour = /(?:每|every)\s*(\d{1,2})\s*(?:小时|时|h|hours?)/.exec(s);
  if (everyHour) {
    const n = Math.max(1, Math.min(23, Number(everyHour[1])));
    return { cron: `0 */${n} * * *`, summary: `每 ${n} 小时整点执行` };
  }

  const timeMatch = /(\d{1,2})(?::(\d{2}))?\s*(am|pm)?/.exec(s);
  let hour = timeMatch ? Number(timeMatch[1]) : 9;
  const min = timeMatch && timeMatch[2] ? Number(timeMatch[2]) : 0;
  if (timeMatch?.[3] === "pm" && hour < 12) hour += 12;
  if (timeMatch?.[3] === "am" && hour === 12) hour = 0;
  hour = Math.max(0, Math.min(23, hour));
  const safeMin = Math.max(0, Math.min(59, min));
  const hm = `${String(hour).padStart(2, "0")}:${String(safeMin).padStart(2, "0")}`;

  if (s.includes("工作日") || s.includes("weekday") || s.includes("mon-fri")) {
    return { cron: `${safeMin} ${hour} * * 1-5`, summary: `每个工作日 ${hm}` };
  }
  if (s.includes("每周一") || s.includes("monday") || s.includes("weekly")) {
    return { cron: `${safeMin} ${hour} * * 1`, summary: `每周一 ${hm}` };
  }
  if (s.includes("每天") || s.includes("每日") || s.includes("daily") || s.includes("every day")) {
    return { cron: `${safeMin} ${hour} * * *`, summary: `每天 ${hm}` };
  }
  return null;
}
