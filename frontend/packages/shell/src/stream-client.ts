import type { ShellRequest } from "./snapshot-client";

const SESSIONS_ENDPOINT = "/api/v1/shell/streams";
const ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

export interface StreamSession {
  id: string;
  title: string;
}

export interface StreamIntent {
  app: string;
  path?: string;
  route?: string;
  page?: string;
}

const INTENT_VALUE = /^[A-Za-z0-9._\- ?=&#:/]*$/;

function validIntentValue(value: unknown, max: number, allowSlash: boolean): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= max &&
    (allowSlash || !value.includes("/")) && INTENT_VALUE.test(value);
}

function parseStreamIntent(value: unknown): StreamIntent {
  if (typeof value !== "object" || value === null) throw new Error("invalid stream intent");
  const record = value as Record<string, unknown>;
  if (!validIntentValue(record.app, 64, false)) throw new Error("invalid stream intent");
  const intent: StreamIntent = { app: record.app };
  for (const key of ["path", "route"] as const) {
    const field = record[key];
    if (field !== undefined) {
      if (!validIntentValue(field, key === "path" ? 2048 : 512, true)) {
        throw new Error("invalid stream intent field");
      }
      intent[key] = field;
    }
  }
  if (record.page !== undefined) {
    if (!validIntentValue(record.page, 128, false)) throw new Error("invalid stream intent field");
    intent.page = record.page;
  }
  return intent;
}

/** Maps a guest intent to the native Shell route, or null when unknown. */
export function streamIntentPath(intent: StreamIntent): string | null {
  switch (intent.app) {
    case "files": return "/app/files";
    case "store": return "/app/store";
    case "settings": return intent.page ? `/settings/${encodeURIComponent(intent.page)}` : "/settings";
    default: return null;
  }
}

export interface StreamWindowInfo {
  id: string;
  title: string;
  appId: string;
  appInstance?: string;
  csd: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  floating: boolean;
  dialog: boolean;
  display: number;
}

export interface StreamWindowEvent {
  kind: "move_started" | "move_delta" | "move_ended" | "resize_started" | "resize_ended" | "window_closed" | "focus_changed" | "minimize" | "maximize" | "fullscreen" | "window_menu" | "toggle_maximize";
  id: string;
  axis?: "both" | "horizontal" | "vertical";
  edges?: string;
  value?: boolean;
  x?: number;
  y?: number;
  display?: number;
}

const WINDOW_EVENT_KINDS = new Set([
  "move_started", "move_delta", "move_ended", "resize_started", "resize_ended", "window_closed", "focus_changed",
  "minimize", "maximize", "fullscreen", "window_menu", "toggle_maximize"
]);
const STATE_KINDS = new Set(["minimize", "maximize", "fullscreen"]);
const WINDOW_ID = /^[A-Za-z0-9._-]{1,64}$/;
const EDGES = /^[nesw]{1,2}$/;

function parseStreamWindowEvent(value: unknown): StreamWindowEvent {
  if (typeof value !== "object" || value === null) throw new Error("invalid window event");
  const record = value as Record<string, unknown>;
  if (typeof record.kind !== "string" || !WINDOW_EVENT_KINDS.has(record.kind) ||
      typeof record.id !== "string" || !WINDOW_ID.test(record.id)) {
    throw new Error("invalid window event");
  }
  const event: StreamWindowEvent = {
    kind: record.kind as StreamWindowEvent["kind"],
    id: record.id
  };
  if (record.axis !== undefined) {
    if (record.axis !== "both" && record.axis !== "horizontal" && record.axis !== "vertical") {
      throw new Error("invalid window event axis");
    }
    event.axis = record.axis;
  }
  if (record.edges !== undefined) {
    if (typeof record.edges !== "string" || !EDGES.test(record.edges)) {
      throw new Error("invalid window event edges");
    }
    event.edges = record.edges;
  }
  if (record.value !== undefined) {
    if (typeof record.value !== "boolean") throw new Error("invalid window event value");
    event.value = record.value;
  }
  if (record.display !== undefined) {
    if (typeof record.display !== "number" || !Number.isInteger(record.display) || record.display < 0 || record.display > 32) {
      throw new Error("invalid window event display");
    }
    event.display = record.display;
  }
  if (STATE_KINDS.has(event.kind) && event.value === undefined) {
    throw new Error("invalid window event state");
  }
  for (const key of ["x", "y"] as const) {
    if (record[key] !== undefined) {
      const coordinate = record[key];
      if (typeof coordinate !== "number" || !Number.isFinite(coordinate) ||
          (event.kind !== "move_delta" && (coordinate < 0 || coordinate > 1))) {
        throw new Error("invalid window event position");
      }
      event[key] = coordinate;
    }
  }
  if (event.kind === "window_menu" && (event.x === undefined || event.y === undefined)) {
    throw new Error("invalid window event position");
  }
  return event;
}

export async function fetchStreamWindows(request: ShellRequest, id: string): Promise<readonly StreamWindowInfo[]> {
  const response = await request(`${streamFramePath(id)}windows`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" }
  });
  if (!response.ok) throw new Error(`stream windows unavailable: ${response.status}`);
  const payload: unknown = await response.json();
  if (typeof payload !== "object" || payload === null || !("windows" in payload) ||
      !Array.isArray(payload.windows) || payload.windows.length > 64) {
    throw new Error("invalid stream window list");
  }
  return payload.windows.map((value: unknown) => {
    if (typeof value !== "object" || value === null) throw new Error("invalid stream window");
    const record = value as Record<string, unknown>;
    if (typeof record.id !== "string" || !WINDOW_ID.test(record.id) ||
        typeof record.title !== "string" || record.title.length > 256 ||
        typeof record.appId !== "string" || record.appId.length > 256 ||
        typeof record.csd !== "boolean") {
      throw new Error("invalid stream window");
    }
    const size = (value: unknown) => typeof value === "number" && Number.isInteger(value) && value >= 0 && value <= 16384 ? value : 0;
    const signed = (value: unknown) => typeof value === "number" && Number.isInteger(value) && value >= -16384 && value <= 16384 ? value : 0;
    const display = typeof record.display === "number" && Number.isInteger(record.display) && record.display >= 0 && record.display <= 32 ? record.display : 0;
    return { id: record.id, title: record.title, appId: record.appId, ...(typeof record.appInstance === "string" && record.appInstance.length <= 256 ? { appInstance: record.appInstance } : {}), csd: record.csd, x: signed(record.x), y: signed(record.y), width: size(record.width), height: size(record.height), floating: record.floating === true, dialog: record.dialog === true, display };
  });
}

export function parseStreamWindowEventsPayload(value: unknown): readonly StreamWindowEvent[] {
  if (typeof value !== "object" || value === null || !("events" in value) ||
      !Array.isArray(value.events) || value.events.length > 64) {
    throw new Error("invalid stream window event list");
  }
  return value.events.map(parseStreamWindowEvent);
}

export async function fetchStreamWindowEvents(request: ShellRequest, id: string, display = 0): Promise<readonly StreamWindowEvent[]> {
  const response = await request(`${streamFramePath(id)}window-events?display=${display}`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" }
  });
  if (!response.ok) throw new Error(`stream window events unavailable: ${response.status}`);
  return parseStreamWindowEventsPayload(await response.json());
}

export async function sendStreamWindowAction(
  request: ShellRequest,
  id: string,
  action: "focus" | "close" | "state",
  windowId: string,
  state?: { minimized: boolean; maximized: boolean; fullscreen: boolean }
): Promise<void> {
  const response = await request(`${streamFramePath(id)}window-action`, {
    method: "POST",
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json", "Content-Type": "application/json" },
    body: JSON.stringify({ action, windowId, state })
  });
  if (!response.ok) throw new Error(`stream window action unavailable: ${response.status}`);
}

export async function fetchStreamIntents(request: ShellRequest, id: string): Promise<readonly StreamIntent[]> {
  const response = await request(`${streamFramePath(id)}intents`, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" }
  });
  if (!response.ok) throw new Error(`stream intents unavailable: ${response.status}`);
  const payload: unknown = await response.json();
  if (typeof payload !== "object" || payload === null || !("intents" in payload) ||
      !Array.isArray(payload.intents) || payload.intents.length > 32) {
    throw new Error("invalid stream intent list");
  }
  return payload.intents.map(parseStreamIntent);
}

export function streamFramePath(id: string): string {
  if (!ID.test(id)) throw new Error("invalid stream session ID");
  return `${SESSIONS_ENDPOINT}/${id}/`;
}

export async function fetchStreamSessions(request: ShellRequest): Promise<readonly StreamSession[]> {
  const response = await request(SESSIONS_ENDPOINT, {
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" }
  });
  if (!response.ok) throw new Error(`stream sessions unavailable: ${response.status}`);
  const payload: unknown = await response.json();
  if (typeof payload !== "object" || payload === null || !("sessions" in payload) ||
      !Array.isArray(payload.sessions) || payload.sessions.length > 64) {
    throw new Error("invalid stream session list");
  }
  return payload.sessions.map((value: unknown) => {
    if (typeof value !== "object" || value === null || !("id" in value) ||
        !("title" in value) || typeof value.id !== "string" || !ID.test(value.id) ||
        typeof value.title !== "string" || value.title.length < 1 || value.title.length > 128) {
      throw new Error("invalid stream session");
    }
    return { id: value.id, title: value.title };
  });
}

export class StreamSessionGoneError extends Error {
  constructor() {
    super("stream session is no longer available");
    this.name = "StreamSessionGoneError";
  }
}

export async function grantStreamSession(request: ShellRequest, id: string): Promise<string> {
  const framePath = streamFramePath(id);
  const response = await request(`${SESSIONS_ENDPOINT}/${id}/grant`, {
    method: "POST",
    cache: "no-store",
    credentials: "same-origin",
    headers: { Accept: "application/json" }
  });
  if (response.status === 404 || response.status === 410) throw new StreamSessionGoneError();
  if (!response.ok) throw new Error(`stream grant unavailable: ${response.status}`);
  const payload: unknown = await response.json();
  if (typeof payload !== "object" || payload === null || !("frameUrl" in payload) ||
      payload.frameUrl !== framePath) {
    throw new Error("invalid stream frame URL");
  }
  return framePath;
}
