export const SHELL_EVENT_VERSION = 1 as const;

export type ShellEventV1 =
  | { eventVersion: 1; kind: "snapshot_changed"; revision: string }
  | { eventVersion: 1; kind: "session_revoked" }
  | { eventVersion: 1; kind: "system_lifecycle"; state: "restarting" | "shutting-down" }
  | { eventVersion: 1; kind: "warnings_changed" }
  | { eventVersion: 1; kind: "app_status_changed" }
  | { eventVersion: 1; kind: "app_catalog_changed" }
  | { eventVersion: 1; kind: "state_changed" }
  | {
      eventVersion: 1;
      kind: "app_operation";
      operationId: string;
      appId?: string;
      action: "install" | "update" | "uninstall" | "start" | "stop";
      state: "running" | "succeeded" | "failed";
      stage: string;
      progress?: number;
      detail?: string;
      errorCode?: string;
      errorDetail?: string;
    };

const REVISION = /^[A-Za-z0-9._-]{1,128}$/;
const TOKEN = /^[A-Za-z0-9._-]{1,64}$/;
const APP_ID = /^[A-Za-z0-9._-]{1,255}$/;

export function parseShellEvent(data: string): ShellEventV1 {
  if (data.length > 1024) throw new Error("shell event too large");
  const value: unknown = JSON.parse(data);
  if (!isRecord(value) || value.eventVersion !== SHELL_EVENT_VERSION) {
    throw new Error("invalid shell event");
  }
  if (value.kind === "session_revoked" && Object.keys(value).length === 2) {
    return value as ShellEventV1;
  }
  if (value.kind === "snapshot_changed" && Object.keys(value).length === 3 &&
      typeof value.revision === "string" && REVISION.test(value.revision)) {
    return value as ShellEventV1;
  }
  if (value.kind === "system_lifecycle" && Object.keys(value).length === 3 &&
      (value.state === "restarting" || value.state === "shutting-down")) {
    return value as ShellEventV1;
  }
  if (value.kind === "warnings_changed" && Object.keys(value).length === 2) {
    return value as ShellEventV1;
  }
  if ((value.kind === "app_catalog_changed" || value.kind === "app_status_changed") && Object.keys(value).length === 2) {
    return value as ShellEventV1;
  }
  if (value.kind === "state_changed" && Object.keys(value).length === 2) {
    return value as ShellEventV1;
  }
  if (value.kind === "app_operation") {
    const allowed = new Set(["eventVersion", "kind", "operationId", "appId", "action", "state", "stage", "progress", "detail", "errorCode", "errorDetail"]);
    if (Object.keys(value).some((key) => !allowed.has(key)) ||
        typeof value.operationId !== "string" || !TOKEN.test(value.operationId) ||
        (value.appId !== undefined && (typeof value.appId !== "string" || !APP_ID.test(value.appId))) ||
        (value.action !== "install" && value.action !== "update" && value.action !== "uninstall" && value.action !== "start" && value.action !== "stop") ||
        (value.state !== "running" && value.state !== "succeeded" && value.state !== "failed") ||
        typeof value.stage !== "string" || !TOKEN.test(value.stage) ||
        (value.progress !== undefined && (typeof value.progress !== "number" || !Number.isInteger(value.progress) || value.progress < 0 || value.progress > 100)) ||
        // eslint-disable-next-line no-control-regex -- reject terminal control characters
        (value.detail !== undefined && (typeof value.detail !== "string" || value.detail.length > 200 || /[\x00-\x1f\x7f]/.test(value.detail))) ||
        (value.errorCode !== undefined && (typeof value.errorCode !== "string" || !TOKEN.test(value.errorCode))) ||
        // eslint-disable-next-line no-control-regex -- reject terminal control characters
        (value.errorDetail !== undefined && (typeof value.errorDetail !== "string" || value.errorDetail.length > 300 || /[\x00-\x1f\x7f]/.test(value.errorDetail)))) {
      throw new Error("invalid shell event");
    }
    return value as ShellEventV1;
  }
  throw new Error("invalid shell event");
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
