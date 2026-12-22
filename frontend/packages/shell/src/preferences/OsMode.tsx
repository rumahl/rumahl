import { createContext, useContext, useEffect, useRef, useState, type PropsWithChildren } from "react";
import type { ShellLiveSource } from "../live-updates";
import { browserProfile } from "./storage";
import { PreferencesHttpError, requestOsMode, type OsMode, type OsModeSettings, type PreferenceScope } from "./client";

/** What a mode exposes. The server stays authoritative; this mirrors it for UI. */
export interface OsModePolicy {
  guided: boolean;
  advancedSettings: boolean;
  browseSystemFiles: boolean;
  terminal: boolean;
  ssh: boolean;
  webConsole: boolean;
}

export function osModePolicy(mode: OsMode): OsModePolicy {
  const developer = mode === "developer";
  const advanced = mode === "advanced" || developer;
  return {
    guided: mode === "guided",
    advancedSettings: advanced,
    browseSystemFiles: advanced,
    terminal: developer,
    ssh: developer,
    webConsole: developer
  };
}

type OsModeError = "unavailable" | "conflict" | "forbidden" | null;

interface OsModeContextValue {
  mode: OsMode;
  policy: OsModePolicy;
  deviceMode: OsMode | null;
  terminalAvailable: boolean;
  keepTerminal: boolean;
  setKeepTerminal: (keep: boolean) => Promise<boolean>;
  terminalNative: boolean;
  terminalSandbox: boolean;
  ready: boolean;
  saving: boolean;
  error: OsModeError;
  /** Changes the mode. Raising to advanced/developer requires the account password. */
  change: (scope: PreferenceScope, mode: OsMode | null, password?: string) => Promise<boolean>;
}

const Context = createContext<OsModeContextValue | null>(null);
const guidedSettings: OsModeSettings = { settingsVersion: 1, ownerId: "demo", revision: 0, user: { osMode: "guided" }, device: { osMode: null }, effective: { osMode: "guided" } };

export function OsModeProvider({ live, children }: PropsWithChildren<{ live: ShellLiveSource | undefined }>) {
  // Fail closed: until the server answers, the shell behaves as guided.
  const [settings, setSettings] = useState<OsModeSettings | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<OsModeError>(null);
  const current = useRef<OsModeSettings | null>(null);
  const writer = useRef<OsModeContextValue["change"]>(async () => false);

  useEffect(() => {
    const profile = browserProfile();
    const controller = new AbortController();
    let reading = false;
    let writing = false;
    let generation = 0;
    function apply(value: OsModeSettings) {
      if (controller.signal.aborted) return;
      if (current.current?.ownerId === value.ownerId && current.current.revision === value.revision) return;
      current.current = value;
      setSettings(value);
    }
    async function refresh() {
      if (!live || writing || reading || controller.signal.aborted) return;
      reading = true;
      const started = generation;
      try {
        const value = await requestOsMode(live.request, profile.id, controller.signal);
        if (!controller.signal.aborted && started === generation) {
          apply(value);
          setError((previous) => (previous === "unavailable" || previous === "forbidden" ? null : previous));
        }
      } catch {
        if (!controller.signal.aborted && started === generation) setError("unavailable");
      } finally {
        reading = false;
      }
    }
    if (!live) apply(guidedSettings);
    else {
      void refresh();
      window.addEventListener("rumahl:state-changed", refresh);
      window.addEventListener("rumahl:live-connected", refresh);
    }

    writer.current = async (scope, mode, password) => {
      if (!live) {
        const previous = current.current ?? guidedSettings;
        const user = scope === "user" ? { osMode: mode ?? "guided" } : previous.user;
        const device = scope === "device" ? { osMode: mode } : previous.device;
        apply({ ...previous, revision: previous.revision + 1, user, device,
          effective: { osMode: device.osMode ?? user.osMode } });
        notify();
        return true;
      }
      if (writing || !current.current || controller.signal.aborted) return false;
      writing = true;
      generation += 1;
      setSaving(true);
      setError(null);
      try {
        const value = await requestOsMode(live.request, profile.id, controller.signal, {
          revision: current.current.revision,
          scope,
          mode,
          ...(password ? { password } : {})
        });
        apply(value);
        notify();
        return true;
      } catch (failure) {
        if (controller.signal.aborted) return false;
        if (failure instanceof PreferencesHttpError && failure.status === 409) {
          try { apply(await requestOsMode(live.request, profile.id, controller.signal)); } catch { /* keep last confirmed mode */ }
          setError("conflict");
        } else if (failure instanceof PreferencesHttpError && failure.status === 403) {
          setError("forbidden");
        } else {
          setError("unavailable");
        }
        return false;
      } finally {
        writing = false;
        if (!controller.signal.aborted) setSaving(false);
      }
    };

    const refreshNow = () => { if (!document.hidden) void refresh(); };
    window.addEventListener("focus", refreshNow);
    document.addEventListener("visibilitychange", refreshNow);
    return () => {
      controller.abort();
      window.removeEventListener("rumahl:state-changed", refresh);
      window.removeEventListener("rumahl:live-connected", refresh);
      writer.current = async () => false;
      window.removeEventListener("focus", refreshNow);
      document.removeEventListener("visibilitychange", refreshNow);
    };
  }, [live]);

  const mode = settings?.effective.osMode ?? "guided";
  const owner = settings?.ownerId;
  const [terminal, setTerminal] = useState<{ owner: string; keep: boolean; sandbox: boolean; native: boolean } | null>(null);
  const terminalRevision = useRef(0);
  const request = live?.request;
  useEffect(() => {
    if (!request || !owner) return;
    const controller = new AbortController();
    const path = `/api/v1/shell/terminal?device=${browserProfile().id}`;
    let reading = false;
    async function refresh() {
      if (reading || controller.signal.aborted) return;
      reading = true;
      const revision = terminalRevision.current;
      try {
        const response = await request!(path, { signal: controller.signal, cache: "no-store" });
        if (!response.ok) return;
        const data = await response.json() as { keep?: unknown; sandbox?: unknown; native?: unknown };
        if (!controller.signal.aborted && revision === terminalRevision.current) {
          setTerminal({ owner: owner!, keep: data.keep === true, sandbox: data.sandbox === true, native: data.native === true });
        }
      } catch { /* Retry without changing the last confirmed settings. */ }
      finally { reading = false; }
    }
    void refresh();
    const timer = window.setInterval(() => { void refresh(); }, 5000);
    return () => { controller.abort(); window.clearInterval(timer); };
  }, [request, owner, mode]);
  const access = terminal?.owner === owner ? terminal : null;
  const keepTerminal = access?.keep === true;

  async function setKeepTerminal(keep: boolean) {
    if (!request || !owner || (keep && mode !== "developer")) return false;
    try {
      const response = await request(`/api/v1/shell/terminal?device=${browserProfile().id}`, {
        method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ keep })
      });
      if (!response.ok) return false;
      terminalRevision.current += 1;
      setTerminal(previous => ({ owner, keep, sandbox: previous?.sandbox ?? false, native: previous?.native ?? false }));
      return true;
    } catch { return false; }
  }
  return <Context value={{
    mode,
    deviceMode: settings?.device.osMode ?? null,
    keepTerminal,
    terminalAvailable: !!settings && (mode === "developer" || keepTerminal),
    setKeepTerminal,
    terminalNative: mode === "developer" && access?.native === true,
    terminalSandbox: access?.sandbox === true,
    policy: osModePolicy(mode),
    ready: settings !== null,
    saving,
    error,
    change: (scope, mode, password) => writer.current(scope, mode, password)
  }}>{children}</Context>;
}

function notify() {
  try { window.dispatchEvent(new Event("rumahl:os-mode-changed")); } catch { /* no window */ }
}

export function useOsMode() {
  const value = useContext(Context);
  if (!value) throw new Error("OS mode provider missing");
  return value;
}

export function useOsModePolicy(): OsModePolicy {
  return useOsMode().policy;
}

export function useTerminalAvailable() {
  return useContext(Context)?.terminalAvailable ?? false;
}

/** The policy for components that may render outside the provider; fail closed to guided. */
export function useOptionalOsModePolicy(): OsModePolicy {
  return useContext(Context)?.policy ?? osModePolicy("guided");
}
