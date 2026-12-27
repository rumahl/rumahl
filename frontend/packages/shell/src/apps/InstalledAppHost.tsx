import { dismissWebNotification, keepWebNotification } from "../shell/notification-inbox";
import { useCallback, useEffect, useRef, useState } from "react";
import { useParams } from "react-router";
import { useTheme } from "@rumahl/ui";
import type { BridgeTheme } from "@rumahl/contracts/bridge";
import { useShell } from "../shell/ShellContext";
import { useI18n } from "../i18n";
import { useWindowLocation } from "../routing/routes";
import { appPath } from "../routing/paths";
import { useWindowId } from "../routing/window-location";
import { CATALOG_REFRESH_EVENT, storeAppIconSrc, useAppCatalog, useStoreAppIcons } from "./AppCatalog";
import { AppIcon } from "./AppTile";
import { attachAppBridge, postAppBridgeEvent, type AppBridgeHandlers } from "./bridge";
import { attachProviderChannel } from "./provider-channel";
import { invokeProvider, registerProviderChannel } from "./providers";
import { readShellTheme } from "./shell-theme";
import {
  BRIDGE_CAPABILITY_LIST,
  BRIDGE_NOTIFICATION_ACTION_TOPIC,
  BRIDGE_PET_ACTION_TOPIC,
  BRIDGE_PET_INTERACTION_TOPIC,
  type BridgePetActionRegistration,
  type BridgeWeatherWarning
} from "@rumahl/contracts/bridge";
import {
  fetchAppGrantState, fetchAppSettings, invokeCapability as requestCapabilityInvocation, launchApp,
  readAppFileContent, requestAppNetwork, updateAppSettings, writeAppFileContent,
  AppActionError, NetworkConsentRequiredError, NetworkPrivateConsentRequiredError, SafeModeError,
  type AppPermissionRequestInfo, type InstalledApp
} from "./client";
import { AppFilePickerDialog, type FilePickerRequest } from "./FilePickerDialog";
import { ExplorerDialog } from "./files/ExplorerDialog";
import type { Item as FileItem } from "./files/types";
import { NetworkConsentDialog, type NetworkConsentRequest } from "./NetworkConsentDialog";
import { PermissionConsentDialog, type PermissionConsentRequest } from "./PermissionConsentDialog";
import { AppFirstRunConsentDialog } from "./AppFirstRunConsentDialog";
import { isResourceScopedPermission } from "./permissions";
import { decodeBridgeBase64, encodeBridgeBase64 } from "./bridge";
import { clearWeatherWarnings, publishWeatherWarnings, registerWarningSource } from "./warnings-client";
import { setLaunching } from "./launching";
import {
  dispatchPetCommand,
  getPetPublicState,
  registerPetAction,
  subscribePetInteractions
} from "./pets/pet-extensions";
import { showToast } from "../shell/toasts";
import { setAppBadge } from "../app-badges";
import { Button, ButtonLink } from "../components/Button";
import { StreamLoading, StreamRenderer } from "../components/StreamRenderer";
import { readRuntimeSubappLaunch, useRuntimeSubapps, type RuntimeSubappLaunch } from "./runtime-subapps";
import { UnavailablePage } from "../pages/UnavailablePage";
import type { ShellRequest } from "../snapshot-client";
import "../routing/route-failure.css";

/**
 * Reports an app lifecycle event (launch failure, crash, unresponsiveness) to
 * the OS so it lands in the central audit log. Best-effort: never blocks the UI.
 */
function postReport(request: ShellRequest, appId: string, event: string, installationId?: string, detail?: string): void {
  void request("/api/v1/shell/report", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ appId, event, ...(installationId ? { installationId } : {}), ...(detail ? { detail } : {}) }),
  }).catch(() => undefined);
}

/** Extracts a short, readable reason from a failed launch request. */
function launchFailureDetail(failure: unknown): string | undefined {
  if (failure instanceof AppActionError) {
    const detail = failure.detail ? `${failure.code}: ${failure.detail}` : failure.code;
    return detail.slice(0, 200);
  }
  if (failure instanceof Error && failure.message) return failure.message.slice(0, 200);
  if (typeof failure === "string" && failure) return failure.slice(0, 200);
  return undefined;
}

interface IframePickerFile {
  name: string;
  type: string;
  lastModified: number;
  data: ArrayBuffer;
}

interface IframePickerRequest {
  id: string;
  multiple: boolean;
  accept: string;
  source: Window;
}

function mimeTypeForFile(name: string): string {
  const extension = name.toLowerCase().split(".").pop() ?? "";
  const types: Record<string, string> = {
    png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", webp: "image/webp",
    gif: "image/gif", heic: "image/heic", heif: "image/heif", svg: "image/svg+xml",
    avif: "image/avif", bmp: "image/bmp", tif: "image/tiff", tiff: "image/tiff",
    mp4: "video/mp4", m4v: "video/x-m4v", mov: "video/quicktime", webm: "video/webm",
    mkv: "video/x-matroska", avi: "video/x-msvideo", mp3: "audio/mpeg", m4a: "audio/mp4",
    wav: "audio/wav", ogg: "audio/ogg", flac: "audio/flac",
    pdf: "application/pdf", json: "application/json", zip: "application/zip",
    txt: "text/plain", md: "text/markdown", csv: "text/csv", html: "text/html",
    css: "text/css", js: "text/javascript", xml: "application/xml",
  };
  return types[extension] ?? "application/octet-stream";
}

const ACCEPT_MIME_EXTENSIONS: Record<string, readonly string[]> = {
  "image/*": ["png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "avif", "bmp", "tif", "tiff", "svg"],
  "video/*": ["mp4", "m4v", "mov", "webm", "mkv", "avi", "ogv"],
  "audio/*": ["mp3", "m4a", "wav", "ogg", "flac", "aac"],
  "text/*": ["txt", "md", "csv", "html", "css", "js", "json", "xml"],
  "image/png": ["png"], "image/jpeg": ["jpg", "jpeg"], "image/webp": ["webp"], "image/gif": ["gif"],
  "image/heic": ["heic"], "image/heif": ["heif"], "image/avif": ["avif"], "image/svg+xml": ["svg"],
  "video/mp4": ["mp4"], "video/webm": ["webm"], "video/quicktime": ["mov"], "video/x-m4v": ["m4v"],
  "audio/mpeg": ["mp3"], "audio/mp4": ["m4a"], "audio/wav": ["wav"], "audio/ogg": ["ogg"],
  "application/pdf": ["pdf"], "application/json": ["json"], "application/zip": ["zip"],
  "text/plain": ["txt"], "text/markdown": ["md"], "text/csv": ["csv"], "text/html": ["html"],
};

/** Parses an input[accept] value into a deduplicated, bounded extension list. */
function acceptExtensions(accept: string): string[] {
  const result: string[] = [];
  const add = (raw: string) => {
    const extension = raw.trim().toLowerCase().replace(/^\*\.?/, "").replace(/^\.+/, "");
    if (!/^[a-z0-9][a-z0-9._+-]*$/.test(extension) || result.includes(extension)) return;
    if (result.length < 96) result.push(extension);
  };
  for (const raw of accept.split(",")) {
    const token = raw.trim().toLowerCase();
    if (!token) continue;
    if (token.startsWith(".") || token.startsWith("*.")) {
      add(token);
      continue;
    }
    for (const extension of ACCEPT_MIME_EXTENSIONS[token] ?? []) add(extension);
  }
  return result;
}

async function readIframePickerFiles(request: ShellRequest, items: FileItem[]): Promise<IframePickerFile[]> {
  return Promise.all(items.map(async item => {
    const response = await request(`/api/v1/files/content?id=${encodeURIComponent(item.key)}`, {
      cache: "no-store",
      credentials: "same-origin"
    });
    if (!response.ok) throw new Error("file unavailable");
    return {
      name: item.name,
      type: mimeTypeForFile(item.name),
      lastModified: Date.now(),
      data: await response.arrayBuffer()
    };
  }));
}

/** Opens the rumahl OS Files picker for a file dialog requested by a proxied
 * container app. The selected bytes are handed to the app's injected bridge. */
function IframeFilePickerDialog({ app, request, shellRequest, onDone }: {
  app: InstalledApp;
  request: IframePickerRequest;
  shellRequest: ShellRequest | null;
  onDone: (files: IframePickerFile[] | null) => void;
}) {
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const extensions = acceptExtensions(request.accept);
  const filter = extensions.length > 0
    ? { label: t("files.filter.acceptedTypes", { count: extensions.length }), extensions }
    : undefined;
  const shared = {
    application: app.title,
    title: t("filesBridge.appPick", { title: app.title }),
    description: t("filesBridge.appPickHelp", { title: app.title }),
    busy,
    onClose: () => { if (!busy) onDone(null); },
    ...(filter ? { filter } : {})
  };
  async function deliver(items: FileItem[]) {
    if (busy) return;
    if (!shellRequest) { onDone(null); return; }
    setBusy(true);
    try {
      onDone(await readIframePickerFiles(shellRequest, items));
    } catch {
      onDone(null);
    } finally {
      setBusy(false);
    }
  }
  return request.multiple
    ? <ExplorerDialog {...shared} mode="grant" disabled={busy} onGrant={items => void deliver(items)}>{null}</ExplorerDialog>
    : <ExplorerDialog {...shared} mode="open" onOpen={item => void deliver([item])} />;
}

export function InstalledAppHost() {
  const { appId = "" } = useParams();
  const { apps, preview, status } = useAppCatalog();
  const { t } = useI18n();
  // No visible "Loading apps…" text: the launching app bounces in the dock.
  if (status === "loading") return <div className="installed-app-loading" role="status">
    <span className="installed-app-loading__spinner" aria-hidden="true" />
    <span className="visually-hidden">{t("apps.loading")}</span>
  </div>;
  if (status === "unavailable" && preview.some((item) => item.id === appId)) return <section className="route-failure" role="alert">
    <div className="route-failure__content">
      <div className="route-failure__icon" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <rect x="7" y="9" width="34" height="30" rx="7" /><path d="M7 18h34M13 13.5h.01M17 13.5h.01M24 24v6M24 34h.01" />
        </svg>
      </div>
      <div><h2>{t("apps.catalogUnavailable")}</h2><p>{t("apps.catalogUnavailableHelp")}</p></div>
      <div className="route-failure__actions">
        <Button onClick={() => window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT))}>{t("apps.retry")}</Button>
      </div>
    </div>
  </section>;
  const app = apps.find((item) => item.id === appId);
  if (!app?.launchable) return <UnavailablePage app />;
  return <AppFrame key={`${app.installationId}:${app.version}`} app={app} />;
}
function AppFrame({ app }: { app: InstalledApp }) {
  const { live, snapshot, mode, dispatch, open } = useShell();
  const { apps: catalogApps, status: catalogStatus } = useAppCatalog();
  const storeIcons = useStoreAppIcons();
  const { tokens } = useTheme();
  const { t } = useI18n();
  const params = useParams();
  const windowLocation = useWindowLocation();
  const windowId = useWindowId();
  const displayQuery = new URLSearchParams(windowLocation ? (windowLocation.split("?")[1]?.split("#")[0] ?? "") : "");
  const displayNumber = Number(displayQuery.get("display") ?? "0");
  const display = Number.isInteger(displayNumber) && displayNumber >= 2 ? displayNumber - 1 : 0;
  const liveRef = useRef(live);
  liveRef.current = live;
  const hasLive = live !== undefined;
  const initialSubapp = useRef<RuntimeSubappLaunch | null>(null);
  initialSubapp.current = display === 0 ? readRuntimeSubappLaunch(displayQuery) : null;
  const frameRef = useRef<HTMLIFrameElement>(null);
  // One consent dialog at a time; the app's bridge request parks here until
  // the user picked files or declined.
  const [filePicker, setFilePicker] = useState<FilePickerRequest | null>(null);
  const [iframeFilePicker, setIframeFilePicker] = useState<IframePickerRequest | null>(null);
  const iframePickerCurrent = useRef<IframePickerRequest | null>(null);
  const iframePickerQueue = useRef<IframePickerRequest[]>([]);
  const [networkConsent, setNetworkConsent] = useState<NetworkConsentRequest | null>(null);
  const [permissionConsent, setPermissionConsent] = useState<PermissionConsentRequest | null>(null);
  const [permissionGate, setPermissionGate] = useState<"checking" | "needed" | "ready" | "denied">("checking");
  const [pendingPermissions, setPendingPermissions] = useState<readonly AppPermissionRequestInfo[]>([]);
  const [frame, setFrame] = useState<string | null>(null);
  const { owner: notificationOwner } = useRuntimeSubapps();
  const [stream, setStream] = useState<{ id: string; title: string; guestChrome: boolean; windowBridge: boolean; startupSubapp: RuntimeSubappLaunch | null } | null>(null);
  const [failed, setFailed] = useState(false);
  const [failureDetail, setFailureDetail] = useState<string | null>(null);
  const [safeMode, setSafeMode] = useState(false);
  const cancel = useRef<() => void>(() => {});
  const loaded = useRef(false);
  const frameRejected = useRef(false);
  const [retry, setRetry] = useState(0);
  const [slowLaunch, setSlowLaunch] = useState(false);
  const appIcon = storeAppIconSrc(storeIcons, app.id);
  const launchIcon = <AppIcon app={{ id: app.id, title: app.title, system: Boolean(app.system), ...(appIcon ? { icon: appIcon } : {}) }} />;
  const launchLabel = app.runtime === "container"
    ? t("apps.startingContainer")
    : app.runtime === "upstream"
      ? t("apps.startingRuntime")
      : t("apps.starting");
  const launchDetail = app.runtime === "container"
    ? t("apps.startingContainerHelp")
    : undefined;
  const stillInstalled = catalogStatus !== "ready" || catalogApps.some((candidate) => candidate.id === app.id && candidate.installationId === app.installationId);
  const pending = !frame && !stream && !failed && !safeMode && permissionGate !== "denied";
  useEffect(() => {
    if (!pending) return;
    setSlowLaunch(false);
    const timer = window.setTimeout(() => setSlowLaunch(true), 20_000);
    return () => window.clearTimeout(timer);
  }, [app.id, app.installationId, app.version, retry, pending]);
  useEffect(() => {
    if (!live) {
      setPermissionGate("ready");
      setPendingPermissions([]);
      return;
    }
    const controller = new AbortController();
    setPermissionGate("checking");
    fetchAppGrantState(live.request, app, controller.signal)
      .then((state) => {
        if (controller.signal.aborted) return;
        const now = Math.floor(Date.now() / 1000);
        const granted = new Set(state.grants
          .filter((grant) => grant.expiresAt === null || grant.expiresAt > now)
          .map((grant) => grant.permission));
        const pending = state.requests.filter((request) =>
          request.required && !isResourceScopedPermission(request.permission) && !granted.has(request.permission));
        setPendingPermissions(pending);
        setPermissionGate(pending.length > 0 ? "needed" : "ready");
      })
      .catch(() => { if (!controller.signal.aborted) setPermissionGate("ready"); });
    return () => controller.abort();
  }, [live, app.id, app.installationId, app.version]);
  useEffect(() => {
    if (!hasLive || permissionGate !== "ready") return;
    const startupSubapp = initialSubapp.current;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    let lease: string | undefined;
    cancel.current = () => { controller.abort(); clearTimeout(timer); };
    setFrame(null); setStream(null); setFailed(false); setFailureDetail(null); setSafeMode(false);
    if (windowId && display === 0) {
      dispatch({ type: "set-window-chrome", id: windowId, frameless: false });
    }
    let presented = false;
    async function renew() {
      const current = liveRef.current;
      if (!current) return;
      const { request, demo } = current;
      try {
        const launch = await launchApp(request, app, window.location.origin, controller.signal, lease, demo, startupSubapp?.id);
        if (controller.signal.aborted) return;
        lease = launch.kind === "stream" ? launch.sessionId : launch.lease;
        setSafeMode(false);
        if (launch.kind === "stream") {
          presented = true;
          setFrame(null);
          if (windowId) {
            dispatch({ type: "set-window-stream", id: windowId, streamId: launch.sessionId });
          }
          setStream(currentStream => ({
            id: launch.sessionId,
            title: launch.title,
            guestChrome: launch.guestChrome,
            windowBridge: launch.windowBridge,
            startupSubapp: launch.subappStarted ? startupSubapp :
              currentStream?.id === launch.sessionId ? currentStream.startupSubapp : null
          }));
        } else {
          setStream(null);
          if (!presented) {
            // Probe reachability before mounting the iframe. Including the
            // same-site app cookie makes the launch redirect succeed; without
            // credentials the browser followed it to the app root without the
            // cookie and logged a misleading 403 to the console.
            try {
              const probeSignal = AbortSignal.any([controller.signal, AbortSignal.timeout(10_000)]);
              await fetch(launch.frameUrl, {
                mode: "no-cors",
                cache: "no-store",
                credentials: "include",
                signal: probeSignal,
              });
            } catch (probeFailure) {
              if (controller.signal.aborted) return;
              const probeDetail = probeFailure instanceof DOMException
                && (probeFailure.name === "TimeoutError" || probeFailure.name === "AbortError")
                ? "timeout: the app did not answer within 10 seconds"
                : `network: ${launchFailureDetail(probeFailure) ?? "the app could not be reached"}`;
              postReport(request, app.id, "launch-failed", app.installationId, probeDetail);
              setFailureDetail(probeDetail);
              setFailed(true);
              return;
            }
            if (controller.signal.aborted) return;
            presented = true;
            frameRejected.current = false;
            setFrame(launch.frameUrl);
          }
        }
        timer = setTimeout(() => { void renew(); }, launch.renewAfterSeconds * 1000);
      } catch (failure) {
        if (controller.signal.aborted) return;
        if (failure instanceof SafeModeError) {
          setSafeMode(true);
          setFailed(false);
          return;
        }
        if (presented) {
          // A transient renewal hiccup must not tear down a running app or
          // stream. A revoked installation/grant is terminal, though: drop the
          // frame immediately instead of keeping a revoked app on screen.
          const terminal = failure instanceof AppActionError && (failure.status === 404 || failure.status === 403);
          if (!terminal) {
            timer = setTimeout(() => { void renew(); }, 15_000);
            return;
          }
          const detail = launchFailureDetail(failure);
          cancel.current();
          postReport(request, app.id, "launch-failed", app.installationId, detail);
          setFailureDetail(detail ?? null);
          setFrame(null);
          setStream(null);
          setFailed(true);
          window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
          return;
        }
        const detail = launchFailureDetail(failure);
        postReport(request, app.id, "launch-failed", app.installationId, detail);
        setFailureDetail(detail ?? null);
        setFrame(null);
        setStream(null);
        setFailed(true);
      }
    }
    void renew();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [hasLive, app.id, app.installationId, app.version, retry, permissionGate]);
  // Bounce the app's dock icon while neither presentation is ready yet.
  const relaunch = useCallback(() => setRetry((value) => value + 1), []);
  useEffect(() => () => setLaunching(app.id, false), [app.id]);
  useEffect(() => { setLaunching(app.id, permissionGate === "ready" && !frame && !stream && !failed); }, [app.id, frame, stream, failed, permissionGate]);
  // Watchdog: a cross-origin iframe that never loads (for example because the
  // app's server is down) would otherwise leave the browser's own error page on
  // screen. Fall back to the shell's unavailable state instead.
  useEffect(() => {
    if (!frame || !live) return;
    const request = live.request;
    loaded.current = false;
    const timer = setTimeout(() => {
      if (!loaded.current) {
        const detail = "timeout: the app frame did not finish loading within 45s";
        setFrame(null);
        setFailureDetail(detail);
        setFailed(true);
        postReport(request, app.id, "launch-failed", app.installationId, detail);
      }
    }, 45_000);
    return () => clearTimeout(timer);
  }, [frame, live, app.id]);
  // Local proxy/auth failures render a tiny page that reports the error via
  // postMessage. Replace the iframe with the shell's own error screen instead
  // of leaving an nginx/browser error page in the app window.
  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const data = event.data;
      if (!data || typeof data !== "object" || data.type !== "rumahl:app-error") return;
      const frameWindow = frameRef.current?.contentWindow;
      if (!frameWindow || (event.source !== null && event.source !== frameWindow)) return;
      const code = typeof data.code === "string" ? data.code : "unavailable";
      const status = typeof data.status === "number" && Number.isFinite(data.status) ? data.status : 503;
      const detail = code === "forbidden"
        ? t("apps.errorForbidden", { status })
        : t("apps.errorUnavailable", { status });
      const technical = code === "forbidden"
        ? `HTTP ${status}: app access denied`
        : `HTTP ${status}: app proxy unavailable`;
      frameRejected.current = true;
      cancel.current();
      setFrame(null);
      setStream(null);
      setFailureDetail(detail);
      setFailed(true);
      const request = liveRef.current?.request;
      if (request) postReport(request, app.id, "launch-failed", app.installationId, technical);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [app.id, app.installationId, t]);
  const readTheme = useCallback((): BridgeTheme => readShellTheme(tokens as Record<string, string>), [tokens]);
  // App <-> OS bridge: a sandboxed, opaque-origin app can only reach the shell
  // through postMessage. Rebound only when the frame changes; the handlers are
  // read through a ref so a shell re-render never detaches the listener.
  const bridge = useRef<AppBridgeHandlers | null>(null);
  const recentReports = useRef<number[]>([]);
  const petRegistrations = useRef(new Map<string, () => void>());
  bridge.current = {
    appId: app.id,
    appTitle: app.title,
    version: app.version,
    accountName: snapshot.user.displayName,
    mode,
    capabilities: app.capabilities ?? BRIDGE_CAPABILITY_LIST,
    theme: readTheme,
    notify: (notification) => {
      const notificationId = `web-notification:${crypto.randomUUID()}`;
      if (notificationOwner) keepWebNotification(notificationOwner, {
        id: notificationId, appId: app.id, source: app.title, title: notification.title ?? "",
        body: [notification.message, notification.description].filter(Boolean).join("\n"), createdAt: Date.now()
      });
      const buttons = notification.buttons?.map((button, index) => ({
        label: button.label,
        variant: index === 0 ? "primary" as const : "default" as const,
        onClick: () => {
          if (notificationOwner) dismissWebNotification(notificationOwner, notificationId);
          postAppBridgeEvent(frameRef.current, BRIDGE_NOTIFICATION_ACTION_TOPIC, {
            notificationId,
            actionId: button.id
          });
        }
      }));
      showToast({
        id: notificationId,
        onDismiss: () => { if (notificationOwner) dismissWebNotification(notificationOwner, notificationId); },
        onActivate: () => {
          if (notificationOwner) dismissWebNotification(notificationOwner, notificationId);
          if (windowId) dispatch({ type: "focus-window", id: windowId });
          open(appPath(app.id));
        },
        ...(notification.title ? { title: notification.title } : {}),
        message: notification.message,
        ...(notification.description ? { description: notification.description } : {}),
        variant: notification.variant ?? (notification.emergency ? "error" : "info"),
        ...(notification.duration === undefined ? {} : { duration: notification.duration }),
        ...(buttons ? { buttons } : {}),
        ...(notification.meta ?? app.title ? { meta: notification.meta ?? app.title } : {}),
        ...(notification.image ? { image: notification.image } : {}),
        ...(notification.progress === undefined ? {} : { progress: notification.progress }),
        source: { appId: app.id, appTitle: app.title },
        ...(notification.emergency ? { emergency: true } : {})
      });
    },
    badgeSet: (count) => { setAppBadge(app.id, count); },
    windowControl: (action) => {
      const id = `app:${app.id}`;
      if (action === "focus") dispatch({ type: "focus-window", id });
      else dispatch({ type: action === "minimize" ? "toggle-minimize" : "close-window", id });
      if (action !== "focus" && (mode === "launcher" || mode === "mobile")) open("/");
    },
    report: (event, detail) => {
      const request = liveRef.current?.request;
      if (!request) return;
      const now = Date.now();
      recentReports.current = recentReports.current.filter(at => now - at < 60_000);
      if (recentReports.current.length >= 120) return;
      recentReports.current.push(now);
      postReport(request, app.id, event, app.installationId, detail);
    },
    invokeCapability: async (capability, resource) => {
      if (!live) throw new Error("app unavailable");
      const result = await requestCapabilityInvocation(live.request, capability, resource, new AbortController().signal);
      // A web provider has no live channel: deliver the invocation to its iframe.
      if (result.browser) {
        const value = await invokeProvider(result.browser.appId, capability, resource);
        return { capability, outcome: "invoked", ...(value === undefined ? {} : { result: value }) };
      }
      return { capability: result.capability, outcome: result.outcome, ...(result.result === undefined ? {} : { result: result.result }) };
    },
    petState: () => getPetPublicState(),
    petInteract: (action) => getPetPublicState() !== null && dispatchPetCommand(action, `app:${app.id}`),
    petRegisterAction: (action: BridgePetActionRegistration) => {
      petRegistrations.current.get(action.id)?.();
      const unregister = registerPetAction({
        id: action.id,
        label: action.label,
        ...(action.icon ? { icon: action.icon } : {}),
        appId: app.id,
        invoke: () => postAppBridgeEvent(frameRef.current, BRIDGE_PET_ACTION_TOPIC, { id: action.id })
      });
      if (!unregister) return null;
      petRegistrations.current.set(action.id, unregister);
      return unregister;
    },
    petUnregisterAction: (id) => {
      const unregister = petRegistrations.current.get(id);
      if (!unregister) return false;
      unregister();
      petRegistrations.current.delete(id);
      return true;
    },
    ...(live ? {
      filesRequest: (access) => new Promise((resolve) => {
        setFilePicker({ access, resolve });
      }),
      filesRead: async (key) => {
        const { name, bytes } = await readAppFileContent(live.request, app, key, new AbortController().signal);
        const contentBase64 = encodeBridgeBase64(bytes);
        if (!contentBase64) throw new Error("file too large for the bridge");
        return { name, size: bytes.length, contentBase64 };
      },
      filesWrite: async (key, contentBase64) => {
        const bytes = decodeBridgeBase64(contentBase64);
        if (!bytes) throw new Error("invalid file content");
        return await writeAppFileContent(live.request, app, key, bytes, new AbortController().signal);
      },
      warningRegister: async () => {
        const source = await registerWarningSource(live.request, app.id, new AbortController().signal);
        return { source };
      },
      warningPublish: async (warnings: readonly BridgeWeatherWarning[]) => {
        const accepted = await publishWeatherWarnings(live.request, app.id, warnings, new AbortController().signal);
        return { accepted };
      },
      warningClear: async (ids?: string[]) => {
        const cleared = await clearWeatherWarnings(live.request, app.id, ids, new AbortController().signal);
        return { cleared };
      },
      settings: async () => {
        const settings = await fetchAppSettings(live.request, app, new AbortController().signal);
        return { values: settings.values, secrets: [...settings.secrets] };
      },
      setSettings: async (input) => {
        const settings = await updateAppSettings(live.request, app, input.values, new AbortController().signal);
        return { values: settings.values, secrets: [...settings.secrets] };
      },
      permissionRequest: async (permission, reason) => {
        const state = await fetchAppGrantState(live.request, app, new AbortController().signal);
        const now = Math.floor(Date.now() / 1000);
        const existing = state.grants.find((grant) =>
          grant.permission === permission && (grant.expiresAt === null || grant.expiresAt > now));
        if (existing) return { permission, granted: true, validity: existing.validity };
        const requested = state.requests.find((entry) => entry.permission === permission);
        const why = reason ?? requested?.reason;
        const result = await new Promise<{ granted: boolean; validity?: "session" | "durable" }>((resolve) => {
          setPermissionConsent({ permission, ...(why ? { reason: why } : {}), resolve });
        });
        if (!result.granted || !result.validity) {
          bridge.current?.report?.("bridge-denied", "permission-consent");
          throw new Error("the user declined this permission");
        }
        return { permission, granted: true as const, validity: result.validity };
      },
      netRequest: async (input) => {
        const askConsent = (origin: string, requiresPrivate: boolean) => new Promise<boolean>((resolve) => {
          setNetworkConsent({ origin, requiresPrivate, resolve });
        });
        try {
          return await requestAppNetwork(live.request, app, input, new AbortController().signal);
        } catch (error) {
          const privateConsent = error instanceof NetworkPrivateConsentRequiredError;
          if (!(error instanceof NetworkConsentRequiredError) && !privateConsent) throw error;
          const granted = await askConsent(error.origin, privateConsent);
          if (!granted) {
            bridge.current?.report?.("bridge-denied", "network-consent");
            throw new Error("the user declined network access", { cause: error });
          }
          return await requestAppNetwork(live.request, app, input, new AbortController().signal);
        }
      }
    } : {})
  };
  useEffect(() => {
    const iframe = frameRef.current;
    const handlers = bridge.current;
    if (!iframe || !handlers) return;
    const appBridge = attachAppBridge(iframe, handlers);
    // Open app windows also act as capability providers for other apps. Delivery
    // waits for the app's handshake so it does not race provider registration.
    const provider = attachProviderChannel(iframe, { ready: appBridge.ready });
    const unregister = registerProviderChannel(app.id, provider);
    return () => { appBridge.dispose(); unregister(); provider.dispose(); };
  }, [frame, app.id]);
  // Container apps run on their own origin, so their injected file bridge asks
  // the shell over postMessage instead of touching the parent DOM. Each request
  // opens the rumahl OS Files picker and returns the selected bytes.
  useEffect(() => {
    if (!frame) return;
    const iframe = frameRef.current;
    if (!iframe) return;
    const onMessage = (event: MessageEvent) => {
      if (event.source !== iframe.contentWindow) return;
      const data = event.data as { type?: unknown; id?: unknown; multiple?: unknown; accept?: unknown } | null;
      if (!data || typeof data !== "object" || data.type !== "rumahl:iframe-file-picker" ||
          typeof data.id !== "string" || data.id.length < 1 || data.id.length > 128) return;
      const request: IframePickerRequest = {
        id: data.id,
        multiple: data.multiple === true,
        accept: typeof data.accept === "string" ? data.accept.slice(0, 512) : "",
        source: event.source as Window
      };
      if (iframePickerCurrent.current) {
        iframePickerQueue.current.push(request);
        if (iframePickerQueue.current.length > 32) iframePickerQueue.current.shift();
        return;
      }
      iframePickerCurrent.current = request;
      setIframeFilePicker(request);
    };
    window.addEventListener("message", onMessage);
    return () => {
      window.removeEventListener("message", onMessage);
      const pending = [iframePickerCurrent.current, ...iframePickerQueue.current]
        .filter((item): item is IframePickerRequest => item !== null);
      iframePickerCurrent.current = null;
      iframePickerQueue.current = [];
      setIframeFilePicker(null);
      for (const item of pending) {
        try {
          item.source.postMessage({ type: "rumahl:iframe-file-picker-result", id: item.id, cancelled: true }, "*");
        } catch { /* frame is gone */ }
      }
    };
  }, [frame]);
  function respondIframePicker(files: IframePickerFile[] | null) {
    const current = iframePickerCurrent.current;
    if (!current) return;
    const response = files === null
      ? { type: "rumahl:iframe-file-picker-result", id: current.id, cancelled: true }
      : { type: "rumahl:iframe-file-picker-result", id: current.id, files };
    try {
      current.source.postMessage(response, "*", files?.map(file => file.data) ?? []);
    } catch {
      try { current.source.postMessage(response, "*"); } catch { /* frame is gone */ }
    }
    iframePickerCurrent.current = null;
    setIframeFilePicker(null);
    const next = iframePickerQueue.current.shift();
    if (next) {
      iframePickerCurrent.current = next;
      setIframeFilePicker(next);
    }
  }
  // Pet menu actions belong to the app window that registered them. Closing
  // or reloading the window drops them; the shell never keeps app code alive.
  useEffect(() => () => {
    for (const unregister of petRegistrations.current.values()) unregister();
    petRegistrations.current.clear();
  }, [app.id, frame]);
  // Apps with the pet capability may react to every companion interaction.
  useEffect(() => {
    if (!(app.capabilities ?? BRIDGE_CAPABILITY_LIST).includes("com.rumahl.pets.interact")) return;
    return subscribePetInteractions((interaction) => {
      postAppBridgeEvent(frameRef.current, BRIDGE_PET_INTERACTION_TOPIC, interaction);
    });
  }, [app.id, frame, app.capabilities]);
  // Push `os.theme.changed` whenever the shell switches appearance: once when
  // the theme is (re)bound and on any DOM scheme/theme attribute change.
  useEffect(() => {
    postAppBridgeEvent(frameRef.current, "os.theme.changed", readTheme());
    const scene = document.querySelector(".scene");
    if (!scene) return;
    const observer = new MutationObserver(() => postAppBridgeEvent(frameRef.current, "os.theme.changed", readTheme()));
    observer.observe(scene, { attributes: true, attributeFilter: ["data-scheme", "data-theme"] });
    return () => observer.disconnect();
  }, [readTheme, frame]);
  if (permissionGate === "denied") return <section className="route-failure" aria-label={app.title}>
    <div className="route-failure__content">
      <div className="route-failure__icon" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <path d="M24 6 8 13v10c0 9 6.8 15.4 16 19 9.2-3.6 16-10 16-19V13Z" /><path d="M17 24h14M24 17v14" />
        </svg>
      </div>
      <div role="alert">
        <h2>{t("permissionBridge.firstRunDeniedTitle")}</h2>
        <p>{t("permissionBridge.firstRunDeniedHelp", { app: app.title })}</p>
      </div>
      <div className="route-failure__actions">
        <Button variant="primary" onClick={() => setPermissionGate("needed")}>{t("permissionBridge.firstRunReview")}</Button>
        <Button variant="secondary" onClick={() => open(`/settings/apps/${encodeURIComponent(app.id)}`)}>{t("permissionBridge.firstRunOpenSettings")}</Button>
      </div>
    </div>
  </section>;
  if (safeMode) return <section className="route-failure" aria-label={app.title}>
    <div className="route-failure__content">
      <div className="route-failure__icon" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <path d="M24 6 8 13v10c0 9 6.8 15.4 16 19 9.2-3.6 16-10 16-19V13Z" /><path d="M17 24h14M24 17v14" />
        </svg>
      </div>
      <div role="alert"><h2>{t("apps.safeModeTitle", { title: app.title })}</h2><p>{t("apps.safeModeHelp")}</p></div>
      <div className="route-failure__actions">
        <Button onClick={() => setRetry((value) => value + 1)}>{t("apps.retry")}</Button>
        <ButtonLink variant="secondary" href="/recovery">{t("apps.openRecovery")}</ButtonLink>
      </div>
    </div>
  </section>;
  if (failed) return <section className="route-failure" aria-label={app.title}>
    <div className="route-failure__content">
      <div className="route-failure__icon" aria-hidden="true">
        <svg viewBox="0 0 48 48" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
          <rect x="7" y="9" width="34" height="30" rx="7" /><path d="M7 18h34M13 13.5h.01M17 13.5h.01M24 24v6M24 34h.01" />
        </svg>
      </div>
      <div role="alert"><h2>{stillInstalled ? app.title : t("route.appUnavailable")}</h2><p>{stillInstalled ? t("apps.launchFailed") : t("apps.launchFailedMissing")}</p>{failureDetail ? <p className="route-failure__detail">{failureDetail}</p> : null}</div>
      <div className="route-failure__actions">
        <Button onClick={() => setRetry((value) => value + 1)}>{t("apps.retry")}</Button>
        {stillInstalled ? <Button variant="secondary" onClick={() => open(`/settings/apps/${encodeURIComponent(app.id)}`)}>{t("apps.openAppSettings")}</Button> : null}
      </div>
    </div>
  </section>;
  if (stream) return <StreamRenderer key={stream.id} id={stream.id} appId={app.id} runtime={app.runtime} guestChrome={stream.guestChrome} windowBridge={stream.windowBridge} request={live?.request} title={stream.title} display={display} startupSubapp={stream.startupSubapp} onRelaunch={relaunch} loadingIcon={launchIcon} />;
  if (!frame) return <>
    <StreamLoading title={app.title} icon={launchIcon} label={launchLabel} detail={slowLaunch ? t("apps.launchSlow") : launchDetail} />
    {permissionGate === "needed" && pendingPermissions.length > 0
      ? <AppFirstRunConsentDialog
          app={app}
          requests={pendingPermissions}
          onDone={(granted) => {
            if (granted) {
              setPendingPermissions([]);
              setPermissionGate("ready");
            } else {
              setPermissionGate("denied");
            }
          }}
        />
      : null}
  </>;
  const url = new URL(frame);
  const container = app.runtime === "container";
  if (!container) {
    // Key the fragment off this window's location, not the shared browser URL, so
    // focusing or switching windows never changes the iframe source.
    const query = new URLSearchParams(windowLocation ? (windowLocation.split("?")[1]?.split("#")[0] ?? "") : "");
    query.delete("mode");
    query.delete("display");
    // App navigation is a fragment on the authorized entrypoint, never an asset path.
    url.hash = `/${params["*"] ?? ""}${query.size ? `?${query}` : ""}`;
  }
  // A container app lives on its own installation host, not the shell origin.
  // It needs a real origin for cookies, forms and its own router; the app host
  // proxy keeps shell cookies and identity headers away from it.
  const sandbox = container
    ? "allow-scripts allow-same-origin allow-forms allow-popups allow-downloads allow-modals"
    : "allow-scripts";
  return <>
    <iframe ref={frameRef} className="installed-app-frame" sandbox={sandbox} referrerPolicy="no-referrer"
      {...(container ? { allow: "autoplay; fullscreen; picture-in-picture; screen-wake-lock" } : {})}
      onContextMenu={(event) => event.preventDefault()}
      title={app.title} src={url.href} onLoad={() => {
        if (frameRejected.current) return;
        if (!loaded.current && live) postReport(live.request, app.id, "launched");
        loaded.current = true;
      }} onError={() => {
        const detail = "frame-error: the browser reported an error loading the app";
        frameRejected.current = true;
        cancel.current();
        setFrame(null);
        setFailureDetail(detail);
        setFailed(true);
        if (live) postReport(live.request, app.id, "launch-failed", app.installationId, detail);
      }} />
    {filePicker
      ? <AppFilePickerDialog
          app={app}
          request={filePicker}
          onDone={(result) => {
            filePicker.resolve(result);
            setFilePicker(null);
          }}
        />
      : null}
    {iframeFilePicker
      ? <IframeFilePickerDialog
          app={app}
          request={iframeFilePicker}
          shellRequest={live?.request ?? null}
          onDone={respondIframePicker}
        />
      : null}
    {networkConsent
      ? <NetworkConsentDialog
          app={app}
          request={networkConsent}
          onDone={(granted) => {
            networkConsent.resolve(granted);
            setNetworkConsent(null);
          }}
        />
      : null}
    {permissionConsent
      ? <PermissionConsentDialog
          app={app}
          request={permissionConsent}
          onDone={(result) => {
            permissionConsent.resolve(result);
            setPermissionConsent(null);
          }}
        />
      : null}
  </>;
}
