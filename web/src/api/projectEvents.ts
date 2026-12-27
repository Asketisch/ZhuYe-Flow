import { fetchSseStream } from "./client";

export interface ProjectEventMessage {
  event_type: string;
  project_id: string;
  entity_id?: string | null;
  ts: string;
  payload?: Record<string, unknown>;
}

/**
 * 订阅项目级实时 SSE 事件流（基于 HttpOnly Cookie 与 fetchSseStream，带指数退避重连）。
 * 返回取消订阅函数，组件卸载时必须调用。
 */
export function subscribeProjectEvents(
  projectId: string,
  onEvent: (event: ProjectEventMessage) => void,
): () => void {
  const controller = new AbortController();
  let stopped = false;
  let retryMs = 1000;

  async function loop() {
    while (!stopped && !controller.signal.aborted) {
      try {
        await fetchSseStream(`/api/v1/projects/${encodeURIComponent(projectId)}/events`, {
          signal: controller.signal,
          onEvent: (eventName, data) => {
            retryMs = 1000;
            if (eventName === "connected") return;
            const payload =
              data && typeof data === "object"
                ? (data as ProjectEventMessage)
                : {
                    event_type: eventName,
                    project_id: projectId,
                    ts: new Date().toISOString(),
                  };
            onEvent({
              ...payload,
              event_type: payload.event_type || eventName,
            });
          },
        });
      } catch {
        // 网络抖动或服务重启时走退避重连；卸载 abort 时立即退出循环。
      }
      if (stopped || controller.signal.aborted) break;
      await new Promise((r) => setTimeout(r, retryMs));
      retryMs = Math.min(retryMs * 2, 15000);
    }
  }

  void loop();
  return () => {
    stopped = true;
    controller.abort();
  };
}
