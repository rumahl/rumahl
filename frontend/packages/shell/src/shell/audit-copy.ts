import type { AuditEvent } from "../apps/recovery-client";
import type { MessageKey } from "@rumahl/ui/i18n/locales/en";

type Translate = (key: MessageKey, parameters?: Readonly<Record<string, string | number>>) => string;

export interface AuditAppLookup {
  id: string;
  title: string;
  subapp?: { parent: string; id: string } | undefined;
}

export type AuditLevel = "information" | "warning" | "error";

export function auditLevel(outcome: AuditEvent["outcome"]): AuditLevel {
  return outcome === "failure" ? "error" : outcome === "denied" ? "warning" : "information";
}

const ACTION_KEYS: Readonly<Record<string, MessageKey>> = {
  "sign-in": "audit.action.sign-in",
  "sign-in-failed": "audit.action.sign-in-failed",
  "sign-out": "audit.action.sign-out",
  "reauthenticate": "audit.action.reauthenticate",
  "reauthenticate-failed": "audit.action.reauthenticate-failed",
  "os-mode-changed": "audit.action.os-mode-changed",
  "app-launched": "audit.action.app-launched",
  "app-launch-failed": "audit.action.app-launch-failed",
  "app-runtime-started": "audit.action.app-runtime-started",
  "app-runtime-stopped": "audit.action.app-runtime-stopped",
  "app-operation-started": "audit.action.app-operation-started",
  "app-installed": "audit.action.app-installed",
  "app-uninstalled": "audit.action.app-uninstalled",
  "app-imported": "audit.action.app-imported",
  "capability-invoked": "audit.action.capability-invoked",
  "capability-denied": "audit.action.capability-denied",
  "grant-issued": "audit.action.grant-issued",
  "grant-revoked": "audit.action.grant-revoked",
  "app-file-access": "audit.action.app-file-access",
  "host-file-changed": "audit.action.host-file-changed",
  "app-crashed": "audit.action.app-crashed",
  "app-background-error": "audit.action.app-background-error",
  "app-unresponsive": "audit.action.app-unresponsive",
  "service-started": "audit.action.service-started",
  "service-stopped": "audit.action.service-stopped",
  "service-stale": "audit.action.service-stale",
  "service-recovered": "audit.action.service-recovered",
  "self-heal": "audit.action.self-heal",
  "maintenance": "audit.action.maintenance",
  "system-started": "audit.action.system-started",
  "system-stopped": "audit.action.system-stopped",
  "activity": "audit.action.activity"
};

const FAILURE_TITLE_KEYS: Readonly<Record<string, MessageKey>> = {
  "activity": "audit.action.activity-failed",
  "host-file-changed": "audit.action.host-file-failed",
  "app-runtime-started": "audit.action.app-start-failed",
  "app-runtime-stopped": "audit.action.app-stop-failed",
  "app-uninstalled": "audit.action.app-remove-failed",
  "app-installed": "audit.action.app-install-failed"
};

export function auditActionLabel(t: Translate, action: string): string {
  const key = ACTION_KEYS[action];
  if (key) return t(key);
  return action.replace(/-/g, " ").replace(/\b\w/g, (character) => character.toUpperCase());
}

function methodDetailKey(code: string): MessageKey | null {
  if (code === "network-consent" || code.startsWith("os.net.") || code === "net.request") return "audit.detail.network-access";
  if (code.startsWith("files.") || code.startsWith("os.files")) return "audit.detail.file-access";
  if (code === "os.notification") return "audit.detail.notifications";
  if (code.startsWith("os.settings")) return "audit.detail.app-settings";
  if (code.startsWith("os.window")) return "audit.detail.window-controls";
  if (code.startsWith("os.capabilities")) return "audit.detail.other-app-feature";
  return null;
}

function methodPhrase(t: Translate, code: string | null): string | null {
  if (!code) return null;
  const key = methodDetailKey(code);
  return key ? t(key) : null;
}

function backgroundDetail(t: Translate, code: string | null): string | null {
  if (!code) return null;
  if (code === "script-error") return t("audit.detail.script-error");
  if (code === "unhandled-rejection") return t("audit.detail.unhandled-rejection");
  if (code === "network-consent") return t("audit.detail.network-consent");
  const key = methodDetailKey(code);
  return key ? t(key) : null;
}

function friendlyTarget(t: Translate, target: string | null | undefined): string | null {
  if (!target) return null;
  if (target === "shell") return t("audit.target.shell");
  if (target === "platform") return t("audit.target.system");
  if (target === "files-migrated") return t("audit.target.files");
  if (target === "sensor critical" || target === "sensor warning" || target === "sensor recovered" || target === "sensor") return t("audit.target.sensors");
  if (target === "runtime-file-picker" || target === "file-picker") return t("audit.target.file-picker");
  if (target === "linux-runtime") return t("audit.target.app-window");
  if (target === "app") return t("audit.target.app");
  return target;
}

function withCause(t: Translate, help: string, detail: string | null): string {
  return detail ? `${help} ${t("audit.help.cause", { detail })}` : help;
}

function appById(apps: readonly AuditAppLookup[], id: string | null): AuditAppLookup | undefined {
  return id ? apps.find((app) => app.id === id) : undefined;
}

function locationName(t: Translate, location: string, apps: readonly AuditAppLookup[]): string {
  const path = location.split(/[?#]/, 1)[0] || "/";
  if (path === "/") return t("nav.home");
  if (path === "/activity") return t("nav.activity");
  if (path === "/settings" || path.startsWith("/settings/")) return t("nav.settings");
  if (path.startsWith("/app/")) {
    const id = decodeURIComponent(path.slice("/app/".length).split("/", 1)[0] ?? "");
    return apps.find((app) => app.id === id && !app.subapp)?.title ?? id;
  }
  return path;
}

function activityCopy(t: Translate, event: AuditEvent, apps: readonly AuditAppLookup[], sourceApp: AuditAppLookup | undefined): { description: string; target: string } {
  const value = event.target ?? "";
  if (value.startsWith("navigate ")) {
    const name = locationName(t, value.slice("navigate ".length), apps);
    return { description: t("audit.activity.navigate", { name }), target: name };
  }
  if (value.startsWith("mode ")) {
    const mode = value.slice("mode ".length);
    const name = mode === "desktop" ? t("mode.desktop") : mode === "launcher" ? t("mode.launcher") : mode === "mobile" ? t("mode.mobile") : mode;
    return { description: t("audit.activity.mode", { name }), target: name };
  }
  if (value.startsWith("theme install ")) {
    const name = value.slice("theme install ".length).split(" ", 1)[0] ?? "";
    return { description: t("audit.activity.theme-install", { name }), target: name };
  }
  if (value.startsWith("theme trust ")) {
    const name = value.slice("theme trust ".length);
    return { description: t("audit.activity.theme-trust", { name }), target: name };
  }
  if (value.startsWith("theme revoke ")) {
    const name = value.slice("theme revoke ".length);
    return { description: t("audit.activity.theme-revoke", { name }), target: name };
  }
  if (/^(POST|PUT|PATCH|DELETE) \/api\//.test(value)) {
    if (event.outcome !== "success") {
      const [action, ...parts] = value.split(" · ");
      const status = parts.find((part) => /^HTTP \d{3}$/.test(part))?.slice(5) ?? "?";
      const detail = parts.filter((part) => !/^HTTP \d{3}$/.test(part)).join(" · ");
      const description = t("audit.activity.api-failed", { status, action: action ?? value });
      return {
        description: detail ? `${description} · ${detail}` : description,
        target: t("audit.target.system"),
      };
    }
    return { description: t("audit.activity.generic"), target: t("audit.target.system") };
  }
  if (sourceApp) {
    const detail = value ? ` ${value}` : "";
    return { description: `${t("audit.help.app-activity", { app: sourceApp.title })}${detail}`, target: value || sourceApp.title };
  }
  if (value) return { description: value, target: value };
  return { description: t("audit.help.generic"), target: "—" };
}

export interface DescribedAuditEvent {
  level: AuditLevel;
  title: string;
  source: string;
  target: string;
  description: string | null;
  advice: string | null;
  technical: { action: string; actor: string; target: string | null };
}

export function describeAuditEvent(
  t: Translate,
  event: AuditEvent,
  apps: readonly AuditAppLookup[] = []
): DescribedAuditEvent {
  const actorAppId = event.actor.startsWith("app:") ? event.actor.slice("app:".length) : null;
  const actorApp = appById(apps, actorAppId);
  const rawTarget = event.target ?? null;
  const detailSeparator = rawTarget?.indexOf(" · ") ?? -1;
  const targetKey = detailSeparator >= 0 ? rawTarget!.slice(0, detailSeparator) : rawTarget;
  const targetDetail = detailSeparator >= 0 ? rawTarget!.slice(detailSeparator + 3) : null;
  const targetAppId = targetKey && apps.some((app) => app.id === targetKey && !app.subapp) ? targetKey : null;
  const app = actorApp ?? appById(apps, targetAppId);
  const appName = app?.title ?? actorAppId ?? friendlyTarget(t, targetAppId) ?? friendlyTarget(t, targetKey) ?? t("audit.target.system");
  const level = auditLevel(event.outcome);

  const source = actorApp?.title
    ?? (event.actor === "os" ? t("audit.source.os")
      : event.actor === "system" ? t("audit.source.system")
      : event.actor.startsWith("user:") ? t("audit.source.you")
      : event.actor.startsWith("service:") ? event.actor.slice("service:".length)
      : event.actor.startsWith("app:") ? event.actor.slice("app:".length)
      : event.actor);

  let title = auditActionLabel(t, event.action);
  if (event.outcome === "failure" || event.outcome === "denied") {
    const failureTitle = FAILURE_TITLE_KEYS[event.action];
    if (failureTitle) title = t(failureTitle);
  }

  let description: string | null = null;
  let advice: string | null = null;
  let target = friendlyTarget(t, targetKey) ?? "—";

  const subapp = apps.find((entry) => entry.subapp && `app:${entry.subapp.parent}` === event.actor && targetKey === `subapp:${entry.subapp.id}`);
  if (subapp) target = subapp.title;
  else if (targetAppId) target = app?.title ?? targetAppId;

  switch (event.action) {
    case "app-launch-failed": {
      const help = t("audit.help.app-launch-failed", { app: appName });
      description = withCause(t, help, targetDetail);
      target = app?.title ?? appName;
      break;
    }
    case "app-crashed":
      description = t("audit.help.app-crashed", { app: appName });
      target = app?.title ?? appName;
      break;
    case "app-unresponsive":
      description = t("audit.help.app-unresponsive", { app: appName });
      target = app?.title ?? appName;
      break;
    case "app-background-error": {
      const detail = backgroundDetail(t, event.target);
      description = t("audit.help.app-background-error", { app: appName }) + (detail ? ` ${detail}` : "");
      target = app?.title ?? appName;
      break;
    }
    case "app-operation-started":
      description = t("audit.help.app-operation-started", { app: appName });
      target = app?.title ?? appName;
      break;
    case "app-runtime-started":
      if (event.outcome !== "success") {
        const help = t("audit.help.app-runtime-start-failed", { app: appName });
        description = withCause(t, help, targetDetail);
      }
      target = app?.title ?? friendlyTarget(t, targetKey) ?? target;
      break;
    case "app-runtime-stopped":
      if (event.outcome !== "success") {
        const help = t("audit.help.app-runtime-stop-failed", { app: appName });
        description = withCause(t, help, targetDetail);
      }
      target = app?.title ?? friendlyTarget(t, targetKey) ?? target;
      break;
    case "app-uninstalled":
      if (event.outcome !== "success") {
        const help = t("audit.help.app-uninstall-failed", { app: appName });
        description = withCause(t, help, targetDetail);
      }
      target = app?.title ?? appName;
      break;
    case "app-installed":
      if (event.outcome !== "success") {
        const help = t("audit.help.app-install-failed", { app: appName });
        description = withCause(t, help, targetDetail);
        target = app?.title ?? appName;
      }
      break;
    case "capability-denied": {
      const detail = methodPhrase(t, event.target);
      description = t("audit.help.capability-denied", { app: appName });
      advice = t("audit.help.permission");
      target = detail ?? (event.target ? t("audit.detail.unknown") : "—");
      break;
    }
    case "capability-invoked": {
      const detail = methodPhrase(t, event.target);
      if (detail) {
        description = t("audit.help.permission-used", { app: appName, detail });
        target = detail;
      }
      break;
    }
    case "sign-in-failed":
      description = t("audit.help.sign-in-failed");
      break;
    case "reauthenticate-failed":
      description = t("audit.help.reauthenticate-failed");
      break;
    case "service-stale":
      description = t("audit.help.service-stale");
      break;
    case "self-heal":
      if (event.outcome !== "success") {
        description = withCause(t, t("audit.help.self-heal-failure"), targetDetail);
      }
      break;
    case "activity": {
      const copy = activityCopy(t, event, apps, actorApp);
      description = copy.description;
      target = copy.target;
      break;
    }
    default:
      break;
  }

  if (!description && event.outcome !== "success") {
    description = targetDetail
      ? t("audit.help.generic-failure-detail", { detail: targetDetail })
      : t("audit.help.generic-failure");
  }
  if (!description && event.outcome === "success") description = null;

  return {
    level,
    title,
    source,
    target,
    description,
    advice,
    technical: { action: event.action, actor: event.actor, target: event.target }
  };
}
