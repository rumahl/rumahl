import type { ExtensionContribution, ShellSnapshotV1 } from "./v1";

const MAX_SNAPSHOT_BYTES = 256 * 1024;
const OPAQUE_ID = /^[A-Za-z0-9._-]+$/;
const LOCALE = /^[a-z]{2,3}(?:-(?:[A-Z]{2}|[A-Za-z0-9]{4,8}))*$/;
const STYLESHEET = /^\/shell\/themes\/sha256-[0-9a-f]{64}\.css$/;
const SIMPLE_ID = /^[a-z][a-z0-9-]*$/;
const USERNAME = /^[a-z0-9](?:[a-z0-9._-]{0,30}[a-z0-9])?$/;

export function parseShellSnapshot(value: unknown): ShellSnapshotV1 {
  let serialized: string;
  try {
    serialized = JSON.stringify(value);
  } catch {
    throw new Error("invalid shell snapshot");
  }
  if (!serialized || new TextEncoder().encode(serialized).byteLength > MAX_SNAPSHOT_BYTES) {
    throw new Error("invalid shell snapshot");
  }

  if (
    !hasKeys(value, [
      "snapshotVersion", "uiContractVersion", "extensionApiVersion", "shellBuildId",
      "revision", "user", "theme", "apps", "workspace", "systemStatus", "mode", "contributions"
    ]) ||
    value.snapshotVersion !== 1 ||
    value.uiContractVersion !== 1 ||
    value.extensionApiVersion !== 1 ||
    !validOpaqueId(value.shellBuildId) ||
    !validOpaqueId(value.revision) ||
    !validUser(value.user) ||
    !validTheme(value.theme) ||
    !validApps(value.apps) ||
    !validWorkspace(value.workspace) ||
    !validSystemStatus(value.systemStatus) ||
    (value.mode !== "desktop" && value.mode !== "launcher" && value.mode !== "mobile") ||
    !Array.isArray(value.contributions) ||
    value.contributions.length > 512 ||
    !value.contributions.every(validContribution)
  ) {
    throw new Error("invalid shell snapshot");
  }
  const ids = value.contributions.map((item: ExtensionContribution) => item.id);
  if (new Set(ids).size !== ids.length) {
    throw new Error("invalid shell snapshot");
  }
  return value as unknown as ShellSnapshotV1;
}

function validUser(value: unknown): boolean {
  return hasKeysWithOptional(value, ["displayName", "locale"], ["role", "username"]) &&
    validTitle(value.displayName, 128) &&
    (value.username === undefined || (typeof value.username === "string" && USERNAME.test(value.username))) &&
    typeof value.locale === "string" && LOCALE.test(value.locale) &&
    (value.role === undefined || value.role === "user" || value.role === "manager" ||
      value.role === "administrator" || value.role === "owner");
}

function validTheme(value: unknown): boolean {
  return hasKeys(value, ["id", "stylesheetUrl", "windowChrome", "shellLayout", "launcherLayout", "tokens"]) &&
    validNamespacedId(value.id) &&
    typeof value.stylesheetUrl === "string" && STYLESHEET.test(value.stylesheetUrl) &&
    (value.windowChrome === "standard" || value.windowChrome === "compact") &&
    (value.shellLayout === "dock" || value.shellLayout === "taskbar") &&
    (value.launcherLayout === "springboard" || value.launcherLayout === "drawer") &&
    validTokens(value.tokens);
}

function validTokens(value: unknown): boolean {
  if (!isRecord(value)) return false;
  const entries = Object.entries(value);
  return entries.length <= 48 && entries.every(([, token]) =>
    typeof token === "string" && token.length > 0 && token.length <= 256 && !/[;{}\\<>@]/.test(token)
  );
}

function validApps(value: unknown): boolean {
  if (!Array.isArray(value) || value.length > 256) return false;
  const seen = new Set<string>();
  return value.every((app) => {
    if (!isRecord(app) || !hasKeys(app, ["id", "title", "launchable"])) return false;
    const id = app.id;
    if (typeof id !== "string" || !validNamespacedId(id) || seen.has(id)) return false;
    if (!validTitle(app.title, 256) || typeof app.launchable !== "boolean") return false;
    seen.add(id);
    return true;
  });
}

function validWorkspace(value: unknown): boolean {
  if (value === null) return true;
  if (typeof value !== "string" || value.length === 0 || value.length > 96 * 1024) return false;
  try {
    const parsed: unknown = JSON.parse(value);
    return isRecord(parsed);
  } catch {
    return false;
  }
}

function validSystemStatus(value: unknown): boolean {
  return hasKeys(value, ["protection", "installedAppCount", "observedAtUnixMs", "lastActivityAtUnixMs"]) &&
    (value.protection === "active" || value.protection === "attention") &&
    nonNegativeInteger(value.installedAppCount) && value.installedAppCount <= 0xffffffff &&
    nonNegativeInteger(value.observedAtUnixMs) && value.observedAtUnixMs > 0 &&
    (value.lastActivityAtUnixMs === null ||
      (nonNegativeInteger(value.lastActivityAtUnixMs) && value.lastActivityAtUnixMs <= value.observedAtUnixMs));
}

function validContribution(value: unknown): boolean {
  if (!isRecord(value) || !validNamespacedId(value.id) || !validTitle(value.title, 128)) return false;
  if (value.kind === "command" || value.kind === "search_provider") {
    return hasKeys(value, ["kind", "id", "title", "capability"]) && validNamespacedId(value.capability);
  }
  if (value.kind === "surface") {
    return hasKeysWithOptional(value, [
        "kind", "id", "app", "title", "slot", "surface", "size", "placement", "tone", "icon"
      ], ["entrypoint"]) &&
      validNamespacedId(value.app) &&
      (value.slot === "desktop" || value.slot === "launcher" || value.slot === "both") &&
      (value.surface === "companion" || value.surface === "badge" || value.surface === "panel") &&
      (value.size === "small" || value.size === "medium" || value.size === "large") &&
      (value.placement === "top-left" || value.placement === "top-right" ||
        value.placement === "bottom-left" || value.placement === "bottom-right") &&
      (value.tone === "accent" || value.tone === "neutral" || value.tone === "warm" ||
        value.tone === "cool" || value.tone === "rose" || value.tone === "mint") &&
      (value.icon === "dot" || value.icon === "star" || value.icon === "bolt" ||
        value.icon === "leaf" || value.icon === "moon" || value.icon === "heart" ||
        value.icon === "orbit" || value.icon === "pulse") &&
      (value.entrypoint === undefined || validSimpleId(value.entrypoint));
  }
  return value.kind === "widget" &&
    hasKeysWithOptional(value, ["kind", "id", "title", "slot", "entrypoint"], ["size"]) &&
    value.slot === "dashboard_widgets" && validSimpleId(value.entrypoint) &&
    (value.size === undefined || value.size === "small" || value.size === "medium" || value.size === "large");
}

function validOpaqueId(value: unknown): boolean {
  return typeof value === "string" && value.length > 0 && value.length <= 128 && OPAQUE_ID.test(value);
}

function validNamespacedId(value: unknown): boolean {
  return typeof value === "string" && value.length <= 192 && value.split(".").length >= 3 &&
    value.split(".").every(validSimpleId);
}

function validSimpleId(value: unknown): boolean {
  return typeof value === "string" && value.length > 0 && value.length <= 64 &&
    SIMPLE_ID.test(value) && !value.endsWith("-");
}

function validTitle(value: unknown, maxLength: number): boolean {
  return typeof value === "string" && value.trim().length > 0 &&
    Array.from(value).length <= maxLength && !Array.from(value).some((character) => {
      const codePoint = character.codePointAt(0)!;
      return codePoint <= 31 || (codePoint >= 127 && codePoint <= 159);
    });
}

function nonNegativeInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

function hasKeys(value: unknown, expected: readonly string[]): value is Record<string, unknown> {
  return isRecord(value) && Object.keys(value).length === expected.length &&
    expected.every((key) => Object.hasOwn(value, key));
}

function hasKeysWithOptional(value: unknown, required: readonly string[], optional: readonly string[]): value is Record<string, unknown> {
  if (!isRecord(value)) return false;
  const keys = Object.keys(value);
  return required.every((key) => Object.hasOwn(value, key)) &&
    keys.every((key) => required.includes(key) || optional.includes(key)) &&
    keys.length <= required.length + optional.length;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}
