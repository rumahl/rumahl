import { clearOsDrag, currentOsDrag, hasOsFileDrag, readOsDrag } from "../shell/os-drag";
import { matchRuntimeSubapp, pinRuntimeSubapp, publishRuntimeSubapps, readRuntimeSubappLaunch, runtimeSubappPath, useRuntimeSubapps, type RuntimeSubappLaunch } from "../apps/runtime-subapps";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { useTheme } from "@rumahl/ui";
import { Button } from "@rumahl/ui/components";
import type { ShellRequest } from "../snapshot-client";
import {
  fetchStreamIntents,
  fetchStreamWindows,
  grantStreamSession,
  parseStreamWindowEventsPayload,
  sendStreamWindowAction,
  StreamSessionGoneError,
  streamFramePath,
  streamIntentPath,
  type StreamWindowEvent,
  type StreamWindowInfo
} from "../stream-client";
import "../routing/route-failure.css";
import { useI18n } from "../i18n";
import { useOptionalShell } from "../shell/ShellContext";
import { useDebugCommand } from "../preferences/debug-command";
import { useOptionalOsModePolicy } from "../preferences/OsMode";
import { useWindowLocation } from "../routing/routes";
import { useWindowId } from "../routing/window-location";
import { useOptionalWorkspace } from "../preferences/Workspace";
import { readShellTheme } from "../apps/shell-theme";
import { applyStreamChrome, applyStreamTheme } from "./stream-theme";
import { StreamFilePicker } from "./StreamFilePicker";
import { showToast } from "../shell/toasts";
import { useRegisterTopbarActions } from "../shell/TopbarActions";
import { StreamDebug } from "./StreamDebug";
import { bindStreamDebugShortcut } from "./stream-debug-shortcut";
import {
  applyStreamTransport,
  chooseStreamTransport,
  writeDeviceTransport,
  type StreamTransport as StreamTransportMode
} from "./stream-transport";
import {
  DesktopIcon,
  WarningTriangleIcon,
  WindowExitFullscreenIcon,
  WindowFullscreenIcon,
  WindowMaximizeIcon,
  WindowRestoreIcon,
  WindowStackIcon
} from "../icons";

/**
 * Bind a stream renderer to exactly one OS window. App ids share prefixes
 * (com.rumahl.streamdemo and com.rumahl.streamdemo-default), so a prefix check
 * would bind a renderer to the other stream's window; the session id set at
 * launch is the authoritative match.
 */
export function streamWindowMatches(
  window: { streamId?: string | undefined; location?: string | undefined },
  id: string,
  windowLocation: string | null,
  appId?: string | undefined
): boolean {
  if (window.streamId !== undefined && window.streamId === id) return true;
  if (windowLocation !== null && window.location === windowLocation) return true;
  if (appId === undefined || !window.location) return false;
  return window.location.split(/[?#]/, 1)[0] === `/app/${encodeURIComponent(appId)}`;
}

type StreamDropEffect = "copy" | "move" | "link" | "none";
type StreamDragSession = {
  id: string;
  token?: string;
  start?: Promise<string | null>;
  effect: StreamDropEffect;
  pending?: { x: number; y: number } | undefined;
  moving: boolean;
  lastOverAt: number;
  cancelled: boolean;
  dropping: boolean;
  failed: boolean;
};

function streamDropEffect(action: unknown, accepted: unknown): StreamDropEffect {
  if (accepted === false) return "none";
  if (action === "copy" || action === "move" || action === "link") return action;
  if (action === "ask") return "copy";
  return accepted === true ? "copy" : "none";
}

type Connection = "connecting" | "live" | "lost";
type StreamTransport = {
  readyState?: number;
  addEventListener?: (type: string, listener: () => void) => void;
  removeEventListener?: (type: string, listener: () => void) => void;
  close?: () => void;
};
type StreamWindow = Window & { selkiesTransport?: StreamTransport };

/**
 * One shell-owned stream window. The engine runs with its dashboard disabled
 * ({@code #shared}); the shell owns the window, status and controls. A module
 * level claim keeps two windows from opening the same engine session and
 * superseding each other as primary clients.
 */
const activeStreams = new Map<string, symbol>();
const claimWaiters = new Map<string, Set<() => void>>();
/** Last good picture per stream window, kept in memory while reconnecting. */
const lastStreamFrames = new Map<string, string>();
let captureCanvas: HTMLCanvasElement | null = null;
const MAX_STREAM_FRAMES = 12;

function rememberStreamFrame(key: string, dataUrl: string): void {
  if (lastStreamFrames.has(key)) lastStreamFrames.delete(key);
  lastStreamFrames.set(key, dataUrl);
  while (lastStreamFrames.size > MAX_STREAM_FRAMES) {
    const oldest = lastStreamFrames.keys().next().value as string | undefined;
    if (oldest === undefined) break;
    lastStreamFrames.delete(oldest);
  }
}

/** Snapshots the current decoded guest picture from the same-origin stream frame. */
function captureStreamFrame(frame: HTMLIFrameElement | null): string | null {
  try {
    const doc = frame?.contentDocument;
    if (!doc) return null;
    const video = doc.querySelector<HTMLVideoElement>("video");
    const canvas = doc.querySelector<HTMLCanvasElement>("#videoCanvas");
    let source: CanvasImageSource | null = null;
    let width = 0;
    let height = 0;
    if (video && video.readyState >= 2 && video.videoWidth > 0 && video.videoHeight > 0) {
      source = video;
      width = video.videoWidth;
      height = video.videoHeight;
    } else if (canvas && canvas.width > 0 && canvas.height > 0) {
      source = canvas;
      width = canvas.width;
      height = canvas.height;
    }
    if (!source) return null;
    const scale = Math.min(1, 1280 / Math.max(width, 1));
    const targetWidth = Math.max(1, Math.round(width * scale));
    const targetHeight = Math.max(1, Math.round(height * scale));
    if (!captureCanvas) captureCanvas = document.createElement("canvas");
    if (captureCanvas.width !== targetWidth) captureCanvas.width = targetWidth;
    if (captureCanvas.height !== targetHeight) captureCanvas.height = targetHeight;
    const context = captureCanvas.getContext("2d");
    if (!context) return null;
    context.drawImage(source, 0, 0, targetWidth, targetHeight);
    return captureCanvas.toDataURL("image/webp", 0.72) || captureCanvas.toDataURL("image/jpeg", 0.78);
  } catch {
    // A cross-origin/tainted frame cannot be snapshotted; try a clean canvas next time.
    captureCanvas = null;
    return null;
  }
}

function releaseStreamClaim(key: string, token: symbol): void {
  if (activeStreams.get(key) !== token) return;
  activeStreams.delete(key);
  const waiters = claimWaiters.get(key);
  if (!waiters) return;
  claimWaiters.delete(key);
  for (const waiter of waiters) waiter();
}

/**
 * Close a replaced engine client before its successor connects. A same-tab
 * display takeover otherwise races the old socket and the engine reports it as
 * a killed connection in the outgoing frame.
 */
function closeStreamTransport(transport: StreamTransport | null | undefined): Promise<void> {
  // A frame that never exposed its transport still needs a short grace period:
  // its unload closes the socket asynchronously and a replacement may not
  // connect before that close reaches the engine.
  if (!transport || typeof transport.close !== "function") {
    return new Promise((resolve) => window.setTimeout(resolve, 300));
  }
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      transport.removeEventListener?.("close", finish);
      resolve();
    };
    const timer = window.setTimeout(finish, 600);
    const onClose = () => { window.clearTimeout(timer); finish(); };
    transport.addEventListener?.("close", onClose);
    try {
      transport.close?.();
    } catch {
      onClose();
    }
    if (transport.readyState === 3) onClose();
  });
}

function waitForStreamClaim(key: string, waiter: () => void): () => void {
  const waiters = claimWaiters.get(key) ?? new Set<() => void>();
  waiters.add(waiter);
  claimWaiters.set(key, waiters);
  return () => {
    waiters.delete(waiter);
    if (!waiters.size) claimWaiters.delete(key);
  };
}

export function StreamRenderer({ id, title, request, appId, runtime, guestChrome = false, windowBridge = false, display = 0, startupSubapp, onRelaunch, loadingIcon }: {
  id: string;
  title: string;
  request: ShellRequest | undefined;
  /** Installed app id; its window route is how the OS window is found. */
  appId?: string;
  /** Runtime kind used to explain a slow container/runtime startup. */
  runtime?: string | undefined;
  /** The guest compositor owns the titlebar and draws the window chrome. */
  guestChrome?: boolean;
  /** The guest bridge reports move/resize/state; works with either titlebar. */
  windowBridge?: boolean;
  /** Guest output/display index; the primary window is 0. */
  display?: number;
  startupSubapp?: RuntimeSubappLaunch | null;
  /** Ask the app host to start a fresh session for a stale window. */
  onRelaunch?: (() => void) | undefined;
  loadingIcon?: ReactNode;
}) {
  const workspace = useOptionalWorkspace();
  const windowButtonBehavior = workspace?.effective.fullscreenChrome.streamWindowButton ?? "menu";
  const { t } = useI18n();
  const [filePicker, setFilePicker] = useState<string | null>(null);
  const closeFilePicker = useCallback(() => setFilePicker(null), []);
  const connectingLabel = runtime === "container"
    ? t("apps.connectingContainer")
    : runtime === "upstream"
      ? t("apps.connectingRuntime")
      : t("stream.connecting");
  const connectingDetail = runtime === "container"
    ? t("apps.connectingContainerDetail")
    : runtime === "upstream"
      ? t("apps.connectingRuntimeDetail")
      : undefined;
  const { tokens } = useTheme();
  const shell = useOptionalShell();
  const osMode = useOptionalOsModePolicy();
  const [debugCommandEnabled] = useDebugCommand();
  const canDebug = osMode.terminal && debugCommandEnabled;
  const surfaceRef = useRef<HTMLDivElement>(null);
  const frameRef = useRef<HTMLIFrameElement>(null);
  // Streamed apps keep their own topbar; the streaming host's default topbar is
  // the rumahl-styled one for apps that do not draw controls themselves.
  const streamKey = `${id}:${display}`;
  const [claim, setClaim] = useState<{ id: string; token: symbol } | null>(null);
  const [claimRetry, setClaimRetry] = useState(0);
  const [frameUrl, setFrameUrl] = useState<string | null>(null);
  const [lastFrame, setLastFrame] = useState<string | null>(() => lastStreamFrames.get(streamKey) ?? null);
  const lastFrameRef = useRef<string | null>(lastFrame);
  const lastCaptureRef = useRef(0);
  const [connection, setConnection] = useState<Connection>("connecting");
  // Decoded pixels, not the transport handshake: a socket opens well before the
  // engine paints its first Chrome frame, and a black stage is not "live".
  const [framePainted, setFramePainted] = useState(false);
  const [firstFrameTimedOut, setFirstFrameTimedOut] = useState(false);
  const [connectionNotice, setConnectionNotice] = useState<"connected" | "reconnecting" | null>(null);
  const everLiveRef = useRef(false);
  const connectionNoticeTimerRef = useRef<number | null>(null);
  // The transport the current frame was started on, for the WebRTC watchdog.
  const transportRef = useRef<StreamTransportMode>("websockets");
  const autoRetryRef = useRef(0);
  const relaunchRequestedRef = useRef(false);
  const onRelaunchRef = useRef(onRelaunch);
  onRelaunchRef.current = onRelaunch;
  const resumeAtRef = useRef(0);
  const interruptedWhileHidden = useRef(false);
  const connectionRef = useRef<Connection>("connecting");
  const frameUrlRef = useRef<string | null>(null);
  frameUrlRef.current = frameUrl;
  connectionRef.current = connection;
  const [generation, setGeneration] = useState(0);
  const [grantRetry, setGrantRetry] = useState(0);
  const [domFullscreen, setDomFullscreen] = useState(false);
  const [windowMenu, setWindowMenu] = useState<{ x: number; y: number; left: number; top: number } | null>(null);
  const [debugOpen, setDebugOpen] = useState(false);
  const windowMenuRef = useRef<HTMLDivElement>(null);
  // The live source may be rebuilt whenever the OS snapshot changes; keep the
  // current request in a ref so a new function identity does not tear down and
  // reload a healthy stream.
  const requestRef = useRef(request);
  requestRef.current = request;
  const hasRequest = request !== undefined;
  const shellRef = useRef(shell);
  shellRef.current = shell;

  // Inside a desktop window the stream follows the OS window state, so the
  // dock's fullscreen control maps to rumahl OS fullscreen rather than a
  // browser-local fullscreen element.
  const windowLocation = useWindowLocation();
  const windowId = useWindowId();
  const shellWindow = shell?.state.windows.find((window) => window.id === windowId)
    ?? shell?.state.windows.find((window) =>
      streamWindowMatches(window, id, windowLocation, appId));
  const [guestWindows, setGuestWindows] = useState<readonly StreamWindowInfo[]>([]);
  // Bring the guest toplevel up once the session is live. Without it the first
  // click on the guest's own titlebar can be spent focusing the guest window,
  // which made the maximize control look unresponsive on the first press.
  const guestFocusRef = useRef(false);
  // The primary window's chrome is the app's own. A companion is frameless only
  // when its guest toplevel draws client-side decorations (Chrome); a utility
  // toplevel such as DevTools gets the native rumahl titlebar and its buttons.
  // The guest's reported decoration mode wins for the primary window too: an
  // XWayland toplevel has server-side decorations, and app-only capture never
  // includes them, so hiding the Shell titlebar would leave no controls at all.
  const primaryGuest = guestWindows.find((guest) => guest.display === display && !guest.dialog);
  const windowChrome = display > 0
    ? shellWindow?.frameless === true
    : guestChrome && primaryGuest?.csd === true;
  const guestChromeVisible = windowChrome && (display > 0 || framePainted || everLiveRef.current);
  const fullscreen = shellWindow ? shellWindow.fullscreen === true : domFullscreen;
  const shellWindowRef = useRef(shellWindow);
  shellWindowRef.current = shellWindow;
  const dialogRectRef = useRef<{
    rect: { x: number; y: number; width: number; height: number };
    placement: "floating" | "maximized" | "left" | "right";
    fullscreen: boolean;
  } | null>(null);
  const pointerDownRef = useRef<{ screenX: number; screenY: number } | null>(null);
  const pointerLastRef = useRef<{ screenX: number; screenY: number } | null>(null);
  const dragSessionRef = useRef<StreamDragSession | null>(null);
  const dragLeaveTimerRef = useRef<number | null>(null);
  const dragRef = useRef<{
    windowId: string;
    guestOffset: { x: number; y: number } | null;
    x: number;
    y: number;
    width: number;
    height: number;
    edges?: string;
    needsFloat?: boolean;
    element: HTMLElement | null;
    live: { x: number; y: number; width: number; height: number } | null;
  } | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const rememberFrame = useCallback((show = false) => {
    const snapshot = captureStreamFrame(frameRef.current);
    if (snapshot) {
      lastFrameRef.current = snapshot;
      rememberStreamFrame(streamKey, snapshot);
      if (show) setLastFrame(snapshot);
    } else if (show && lastFrameRef.current) {
      setLastFrame(lastFrameRef.current);
    }
  }, [streamKey]);
  useEffect(() => {
    const cached = lastStreamFrames.get(streamKey) ?? null;
    lastFrameRef.current = cached;
    setLastFrame(cached);
  }, [streamKey]);
  const claimKey = `${id}:${display}`;
  const active = claim?.id === claimKey;
  const guestId = shellWindow?.guestWindowId
    ?? guestWindows.find((window) => window.display === display && !window.dialog)?.id;
  const minimized = shellWindow?.minimized === true;
  const maximized = shellWindow?.placement === "maximized";
  const windowStateRequests = useRef(Promise.resolve());

  useEffect(() => {
    if (!active || !windowBridge || !guestId) return;
    let cancelled = false;
    let retry: number | undefined;
    const send = async (attempt = 0) => {
      const request = requestRef.current;
      if (cancelled || !request) return;
      try {
        await sendStreamWindowAction(request, id, "state", guestId, { minimized, maximized, fullscreen });
      } catch {
        if (!cancelled && attempt < 2) {
          retry = window.setTimeout(() => { void send(attempt + 1); }, 400);
        }
      }
    };
    windowStateRequests.current = windowStateRequests.current.then(() => send());
    return () => { cancelled = true; window.clearTimeout(retry); };
  }, [active, windowBridge, guestId, minimized, maximized, fullscreen, id]);

  useEffect(() => {
    if (guestFocusRef.current || !active || !windowBridge) return;
    const request = requestRef.current;
    const guest = guestWindows.find((item) => item.display === display);
    if (!request || !guest) return;
    guestFocusRef.current = true;
    void sendStreamWindowAction(request, id, "focus", guest.id).catch(() => { guestFocusRef.current = false; });
  }, [active, display, guestWindows, id, windowBridge]);

  useEffect(() => {
    setFirstFrameTimedOut(false);
    if (!active || !frameUrl || framePainted || everLiveRef.current) return;
    const timer = window.setTimeout(() => setFirstFrameTimedOut(true), 45_000);
    return () => window.clearTimeout(timer);
  }, [active, frameUrl, framePainted, generation]);

  useEffect(() => {
    const token = Symbol();
    let disposed = false;
    let unregisterWaiter: (() => void) | undefined;
    const attempt = () => {
      if (disposed) return;
      if (activeStreams.has(claimKey)) {
        setClaim(null);
        unregisterWaiter ??= waitForStreamClaim(claimKey, () => {
          unregisterWaiter = undefined;
          attempt();
        });
        return;
      }
      activeStreams.set(claimKey, token);
      setClaim({ id: claimKey, token });
    };
    attempt();
    return () => {
      disposed = true;
      unregisterWaiter?.();
      const transport = (frameRef.current?.contentWindow as StreamWindow | null)?.selkiesTransport;
      void closeStreamTransport(transport).finally(() => releaseStreamClaim(claimKey, token));
    };
  }, [claimKey, claimRetry]);

  useEffect(() => {
    if (!active || !hasRequest) {
      setFrameUrl(null);
      return;
    }
    let stopped = false;
    setConnection("connecting");
    setFrameUrl(null);

    async function renew() {
      const request = requestRef.current;
      if (!request) return;
      try {
        const path = await grantStreamSession(request, id);
        // The engine reports which transports it serves; a device that already
        // fell back keeps WebSockets for this tab. The key has to be in place
        // before the iframe loads, because the client reads it at startup.
        const transport = await chooseStreamTransport(path);
        transportRef.current = transport;
        applyStreamTransport(path, transport);
        if (!stopped) {
          // The frame path is constant for a session. Setting the same value
          // does not reload the iframe; only a failed grant tears it down.
          setFrameUrl(path);
        }
      } catch (failure) {
        if (!stopped && failure instanceof StreamSessionGoneError && !relaunchRequestedRef.current) {
          // The supervisor no longer knows this session (for example after a
          // shell restart). Reusing it only loops on 404/503, so ask the app
          // host once for a fresh launch instead.
          relaunchRequestedRef.current = true;
          onRelaunchRef.current?.();
          return;
        }
        // Keep a mounted engine client through a transient grant failure: it
        // owns its own reconnect, and tearing the iframe down only loses the
        // display pipeline. Without any frame yet there is nothing to keep.
        if (!stopped && !frameUrlRef.current) setConnection("lost");
      }
    }

    void renew();
    const timer = setInterval(() => { void renew(); }, 30_000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, [active, id, hasRequest, grantRetry]);

  useEffect(() => {
    if (!frameUrl || !active) return;
    let stopped = false;
    let current: StreamTransport | null = null;
    let timer: number | undefined;
    let lostTimer: number | undefined;
    setFramePainted(false);

    const detach = () => {
      if (!current) return;
      current.removeEventListener?.("open", live);
      current.removeEventListener?.("close", lost);
      current.removeEventListener?.("error", lost);
      current = null;
    };
    const live = () => {
      if (stopped) return;
      if (lostTimer !== undefined) window.clearTimeout(lostTimer);
      lostTimer = undefined;
      autoRetryRef.current = 0;
      interruptedWhileHidden.current = false;
      setConnection("live");
    };
    const lost = () => {
      if (stopped) return;
      rememberFrame(true);
      // A reconnect opens a fresh transport after the old one closes. Keep the
      // native status in "connecting" during that grace period; only a session
      // that stays down becomes a visible disconnect.
      setConnection("connecting");
      if (lostTimer !== undefined) window.clearTimeout(lostTimer);
      lostTimer = window.setTimeout(() => {
        // A hidden tab stops its video pipeline by design; do not turn that
        // into a lost session that needs a click to recover.
        if (stopped) return;
        if (document.visibilityState === "visible") setConnection("lost");
        else interruptedWhileHidden.current = true;
      }, 15_000);
    };
    const attach = () => {
      if (stopped) return;
      const frameWindow = frameRef.current?.contentWindow as StreamWindow | null;
      let candidate: StreamTransport | undefined;
      let video: HTMLVideoElement | null;
      let canvasPainted = false;
      try {
        candidate = frameWindow?.selkiesTransport;
        // WebRTC keeps its video in the same document; the data channel has no
        // socket event, so decoded frames are the liveness signal.
        video = frameWindow?.document?.querySelector<HTMLVideoElement>("video") ?? null;
        // A WebSocket client can decode into the engine's canvas instead of a
        // video element (browser sink support varies). The engine counts the
        // chunks it has received, which is the same first-frame signal there.
        const canvas = frameWindow?.document?.querySelector<HTMLCanvasElement>("#videoCanvas");
        const chunks = Number((frameWindow as { videoChunksReceived?: number } | null)?.videoChunksReceived ?? 0);
        canvasPainted = canvas !== null && canvas !== undefined &&
          canvas.width > 0 && canvas.height > 0 && chunks > 0 &&
          canvas.ownerDocument.defaultView?.getComputedStyle(canvas).display !== "none";
      } catch {
        // A failed stream request renders an unavailable page on another
        // origin, so the transport is unreachable. That is a disconnected
        // stream, not a reason to throw out of the poll.
        candidate = undefined;
        video = null;
      }
      // Both cores are loaded from selkies-core.js; only the started one has an
      // open socket. A closed WebSocket global must not mask the WebRTC video.
      const wsOpen = candidate?.readyState === 1;
      // The session has no audio (the supervisor disables it), so the page may
      // start muted and satisfy the browser's autoplay policy. The engine's own
      // Play button then never has to be pressed.
      if (video) {
        if (!video.muted) video.muted = true;
        if (video.paused) void video.play().catch(() => {});
      }
      // Paint is a separate signal from the transport: a WebSocket opens well
      // before the engine's first decoded frame (and stays open across it), so
      // never gate the loading veil on the socket branch alone.
      const painted = (video !== null && video.readyState >= 2 && video.videoWidth > 0 && !video.paused) || canvasPainted;
      if (painted) {
        setFramePainted(true);
        const now = Date.now();
        if (now - lastCaptureRef.current >= 1500) {
          lastCaptureRef.current = now;
          rememberFrame(false);
        }
      }
      if (candidate && wsOpen && candidate !== current) {
        detach();
        current = candidate;
        candidate.addEventListener?.("open", live);
        candidate.addEventListener?.("close", lost);
        candidate.addEventListener?.("error", lost);
        live();
      } else if (!wsOpen && painted) {
        live();
      }
      timer = window.setTimeout(attach, 1000);
    };
    attach();
    return () => {
      stopped = true;
      if (timer !== undefined) window.clearTimeout(timer);
      if (lostTimer !== undefined) window.clearTimeout(lostTimer);
      const outgoing = current;
      detach();
      void closeStreamTransport(outgoing);
    };
  }, [frameUrl, generation, active, rememberFrame]);

  // Routine connection transitions are reported here, in the OS's own glass
  // toast; the engine bar keeps only failures the transport cannot see.
  useEffect(() => {
    if (connectionNoticeTimerRef.current !== null) {
      window.clearTimeout(connectionNoticeTimerRef.current);
      connectionNoticeTimerRef.current = null;
    }
    if (connection === "live" && framePainted) {
      const first = !everLiveRef.current;
      everLiveRef.current = true;
      setConnectionNotice("connected");
      connectionNoticeTimerRef.current = window.setTimeout(() => {
        connectionNoticeTimerRef.current = null;
        setConnectionNotice(null);
      }, first ? 2800 : 1800);
    } else if (connection === "connecting" && everLiveRef.current && framePainted) {
      setConnectionNotice("reconnecting");
    } else {
      setConnectionNotice(null);
    }
    return () => {
      if (connectionNoticeTimerRef.current !== null) {
        window.clearTimeout(connectionNoticeTimerRef.current);
        connectionNoticeTimerRef.current = null;
      }
    };
  }, [connection, framePainted]);

  useEffect(() => {
    if (connection === "live" && framePainted) return;
    const cached = lastFrameRef.current ?? lastStreamFrames.get(streamKey) ?? null;
    if (cached) {
      lastFrameRef.current = cached;
      setLastFrame(cached);
    }
  }, [connection, framePainted, frameUrl, generation, streamKey]);

  // Resume without a click when the tab or the OS window becomes active again.
  // The engine stops its video pipeline for a hidden tab; rebuilding the
  // client on the way back restores the live picture instead of a dead frame.
  const reconnectingRef = useRef(false);
  const reconnect = useCallback(() => {
    setConnection("connecting");
    if (!frameUrlRef.current) {
      setGrantRetry((value) => value + 1);
      return;
    }
    // Remount the existing authorized frame once. Renewing the grant and
    // clearing frameUrl here would create two clients for this display. Close
    // the outgoing socket first so the replacement never supersedes a client
    // that is already on its way out.
    if (reconnectingRef.current) return;
    reconnectingRef.current = true;
    rememberFrame(true);
    const transport = (frameRef.current?.contentWindow as StreamWindow | null)?.selkiesTransport;
    void closeStreamTransport(transport).then(() => {
      reconnectingRef.current = false;
      setGeneration((value) => value + 1);
    });
  }, [rememberFrame]);

  const resumeStream = useCallback(() => {
    if (connectionRef.current !== "lost" && !interruptedWhileHidden.current) return;
    const now = Date.now();
    if (now - resumeAtRef.current < 1500) return;
    resumeAtRef.current = now;
    interruptedWhileHidden.current = false;
    reconnect();
  }, [reconnect]);

  useEffect(() => {
    const onActive = () => {
      if (document.visibilityState === "visible") resumeStream();
    };
    document.addEventListener("visibilitychange", onActive);
    window.addEventListener("focus", onActive);
    return () => {
      document.removeEventListener("visibilitychange", onActive);
      window.removeEventListener("focus", onActive);
    };
  }, [resumeStream]);

  const wasMinimizedRef = useRef(false);
  useEffect(() => {
    const minimized = shellWindow?.minimized === true;
    if (wasMinimizedRef.current && !minimized) resumeStream();
    wasMinimizedRef.current = minimized;
  }, [shellWindow?.minimized, resumeStream]);

  // A dialog brings its own size. The guest layout keeps that size; the OS
  // window grows to it and restores the previous geometry when focus returns
  // to the main window. Chrome's first boot dialogs (terms, metrics, default
  // browser) are the common case.
  const syncFocusedWindow = useCallback(async (focusedId: string) => {
    const request = requestRef.current;
    const shell = shellRef.current;
    const shellWindow = shellWindowRef.current;
    if (!request || !shell || !shellWindow) return;
    let windows;
    try {
      windows = await fetchStreamWindows(request, id);
    } catch {
      return;
    }
    const focused = windows.find((window) => window.id === focusedId);
    if (!focused || focused.width <= 0 || focused.height <= 0) return;
    // A dialog over a multi-window streamed desktop stays inside the stream;
    // only a single app window lets the dialog size the OS window.
    const normalWindows = windows.filter((window) => !window.dialog);
    // A drag or resize in flight owns the geometry; never fight the pointer.
    if (pointerDownRef.current) return;
    const element = [...document.querySelectorAll<HTMLElement>("[data-window-id]")]
      .find((candidate) => candidate.dataset.windowId === shellWindow.id);
    if (!element) return;
    const bounds = element.getBoundingClientRect();
    const current = shellWindow.rect ?? {
      x: bounds.left,
      y: bounds.top,
      width: bounds.width,
      height: bounds.height
    };
    // The stream surface is inset from the OS window by the shell frame.
    // Grow the window by that inset so the guest window is shown 1:1.
    const iframe = element.querySelector("iframe");
    const frameWidth = iframe ? Math.max(0, current.width - iframe.clientWidth) : 0;
    const frameHeight = iframe ? Math.max(0, current.height - iframe.clientHeight) : 0;
    // The dialog is anchored at the guest display's top-left (below any
    // guest topbar), so size the OS window to its right and bottom edge.
    const desired = {
      x: current.x,
      y: current.y,
      width: focused.x + focused.width + frameWidth,
      height: focused.y + focused.height + frameHeight
    };
    // A dialog (Chrome's first-boot terms, metrics and default-browser
    // prompts) keeps its own size in the guest, so the OS window has to take
    // that size instead of showing the dialog clipped in a smaller stream.
    if (focused.dialog && normalWindows.length <= 1) {
      if (!dialogRectRef.current) {
        dialogRectRef.current = {
          rect: { ...current },
          placement: shellWindow.placement ?? "floating",
          fullscreen: shellWindow.fullscreen === true
        };
      }
      if (shellWindow.fullscreen) {
        shell.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: false });
      }
      if (shellWindow.placement !== undefined && shellWindow.placement !== "floating") {
        shell.dispatch({ type: "set-window-placement", id: shellWindow.id, placement: "floating" });
      }
      const changed = Math.abs(current.width - desired.width) > 1 ||
        Math.abs(current.height - desired.height) > 1;
      if (changed) {
        shell.dispatch({
          type: "set-window-rect",
          id: shellWindow.id,
          rect: desired
        });
      }
    } else if (dialogRectRef.current) {
      const saved = dialogRectRef.current;
      dialogRectRef.current = null;
      if (saved.fullscreen) {
        shell.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: true });
      } else {
        shell.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: false });
        shell.dispatch({ type: "set-window-placement", id: shellWindow.id, placement: saved.placement });
        shell.dispatch({ type: "set-window-rect", id: shellWindow.id, rect: saved.rect });
      }
    }
  }, [id]);

  // A streamed app with several toplevels gets one OS window per guest output.
  // The primary renderer polls the inventory and mirrors the second output in a
  // companion window; the companion uses the same session with #display2.
  useEffect(() => {
    if (!active || !hasRequest || display !== 0) return;
    let stopped = false;
    let polling = false;
    let previous: readonly StreamWindowInfo[] = [];
    const poll = async () => {
      const request = requestRef.current;
      if (!request || polling) return;
      polling = true;
      try {
        const list = await fetchStreamWindows(request, id);
        if (stopped) return;
        // A guest surface can disappear during a resize or remap. Keep its
        // companion attached for one snapshot while the same output settles.
        const missing = previous.filter(guest => guest.display > 0 && !guest.dialog &&
          !list.some(current => current.display === guest.display && !current.dialog));
        setGuestWindows([...list, ...missing]);
        previous = list;
      } catch { /* the stream is reconnecting */ }
      finally { polling = false; }
    };
    void poll();
    const timer = window.setInterval(() => { void poll(); }, 1000);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [active, hasRequest, display, id]);

  const { owner: subappOwner, inventory } = useRuntimeSubapps();
  const availableSubapps = appId ? inventory[appId] : undefined;
  const primarySubapp = primaryGuest && availableSubapps ? (matchRuntimeSubapp(primaryGuest.appInstance ?? "", availableSubapps) ?? matchRuntimeSubapp(primaryGuest.appId, availableSubapps))?.id : undefined;
  const startupGuestId = useRef<string | null>(null);
  useEffect(() => {
    if (display === 0 && startupSubapp && primaryGuest && startupGuestId.current === null) startupGuestId.current = primaryGuest.id;
  }, [display, startupSubapp, primaryGuest]);
  const startedSubapp = display === 0 && startupSubapp &&
    (!primaryGuest || !startupGuestId.current || primaryGuest.id === startupGuestId.current)
    ? startupSubapp.id : undefined;
  const resolvedSubapp = primarySubapp ?? startedSubapp;
  const resolvedSubappEntry = resolvedSubapp && availableSubapps
    ? availableSubapps.find(app => app.id === resolvedSubapp)
    : undefined;
  const ownWindowId = shellWindow?.id;
  const dispatchWindow = shell?.dispatch;
  useEffect(() => {
    if (!active || !ownWindowId || !dispatchWindow) return;
    if (display > 0) return; // The primary renderer assigns names to companions.
    if (!primaryGuest && !resolvedSubapp) return;
    dispatchWindow({ type: "set-window-subapp", id: ownWindowId, subapp: resolvedSubapp ?? null });
    if (resolvedSubappEntry && shellWindow?.title !== resolvedSubappEntry.title) {
      dispatchWindow({ type: "set-window-title", id: ownWindowId, title: resolvedSubappEntry.title });
    }
  }, [active, ownWindowId, dispatchWindow, display, primaryGuest, resolvedSubapp, resolvedSubappEntry?.title, shellWindow?.title]);
  // When a guest window on display 0 is replaced by another toplevel (for
  // example after closing one PWA), follow that promotion so the primary OS
  // window and its address stay attached to the window it now shows.
  const primaryGuestId = useRef<string | null>(null);
  useEffect(() => {
    if (display !== 0 || !shell || !shellWindow || shellWindow.id.includes("#display")) return;
    if (!primaryGuest) return;
    const previous = primaryGuestId.current;
    primaryGuestId.current = primaryGuest.id;
    if (previous === null || previous === primaryGuest.id) return;
    if (!appId || !resolvedSubapp) return;
    const canonical = runtimeSubappPath(appId, resolvedSubapp);
    if (shellWindow.location !== canonical) {
      shell.dispatch({ type: "set-window-location", id: shellWindow.id, location: canonical });
    }
  }, [display, primaryGuest, resolvedSubapp, appId, shell, shellWindow]);

  useEffect(() => {
    if (display !== 0 || !shell || !shellWindow || shellWindow.id.includes("#display")) return;
    const base = shellWindow.location?.split("?")[0];
    if (!base) return;
    const wanted = new Map<number, (typeof guestWindows)[number]>();
    for (const window of guestWindows) {
      // A utility toplevel such as Chrome's DevTools draws no chrome of its
      // own; the companion OS window supplies the native titlebar. Wait until
      // the guest compositor has sized the output: connecting while it is
      // still the 320x240 headless default starts the encoder at that size and
      // the companion would show an upscaled, cropped window.
      const sized = window.width >= 640 && window.height >= 480;
      if (!window.dialog && window.display > 0 && sized) wanted.set(window.display, window);
    }
    const own = shell.state.windows.filter((window) =>
      window.id.startsWith(`${shellWindow.id}#display`));
    for (const existing of own) {
      const suffix = Number(existing.id.slice(`${shellWindow.id}#display`.length));
      const wantedDisplay = Number.isInteger(suffix) && suffix >= 2 ? suffix - 1 : null;
      if (wantedDisplay === null || !wanted.has(wantedDisplay)) {
        shell.dispatch({ type: "close-window", id: existing.id });
      }
    }
    for (const [guestDisplay, guest] of wanted) {
      const selkiesDisplay = guestDisplay + 1;
      const companionId = `${shellWindow.id}#display${selkiesDisplay}`;
      const existing = shell.state.windows.find((window) => window.id === companionId);
      const subapp = availableSubapps ? matchRuntimeSubapp(guest.appInstance ?? "", availableSubapps) ?? matchRuntimeSubapp(guest.appId, availableSubapps) : undefined;
      const title = subapp?.title ?? (guest.title || shellWindow.title);
      const companionQuery = new URLSearchParams();
      if (subapp) companionQuery.set("subapp", subapp.id);
      companionQuery.set("display", String(selkiesDisplay));
      const companionLocation = `${base}?${companionQuery.toString()}`;
      // Client-side decorations belong to the guest: it draws its own three
      // buttons, so the host must not put a second titlebar over that stream.
      const frameless = guest.csd === true;
      if (!existing) {
        shell.dispatch({
          type: "open-window",
          window: {
            id: companionId,
            title,
            subtitle: "",
            location: companionLocation,
            // Every secondary guest output is sized to the fixed companion
            // content (958x644) by the guest helper; the host window adds the
            // 1px frame and, when the guest draws no chrome, the titlebar.
            preferredSize: {
              width: 960,
              height: frameless ? 646 : 700
            },
            guestWindowId: guest.id,
            streamId: id,
            ...(subapp ? { runtimeSubappId: subapp.id } : {}),
            frameless
          }
        });
        // Launching a second PWA navigates the primary route to the new subapp
        // long enough to trigger the launch. Once its own guest window exists,
        // restore the primary to the subapp it really displays and bring the
        // new companion window forward.
        const ownSubapp = shellWindow.runtimeSubappId;
        if (appId && ownSubapp && subapp && ownSubapp !== subapp.id) {
          const canonical = runtimeSubappPath(appId, ownSubapp);
          if (shellWindow.location !== canonical) {
            shell.dispatch({ type: "set-window-location", id: shellWindow.id, location: canonical });
          }
          const ownTitle = availableSubapps?.find(item => item.id === ownSubapp)?.title;
          if (ownTitle && shellWindow.title !== ownTitle) {
            shell.dispatch({ type: "set-window-title", id: shellWindow.id, title: ownTitle });
          }
          const requested = readRuntimeSubappLaunch(new URLSearchParams(shellWindow.location?.split("?")[1]?.split("#")[0] ?? ""))?.id;
          if (requested === subapp.id) shell.open(companionLocation);
        }
      } else {
        if (existing.title !== title || existing.frameless !== frameless || existing.guestWindowId !== guest.id) {
          shell.dispatch({ type: "open-window", window: { ...existing, title, frameless, guestWindowId: guest.id } });
        }
        if (existing.runtimeSubappId !== subapp?.id) {
          shell.dispatch({ type: "set-window-subapp", id: existing.id, subapp: subapp?.id ?? null });
        }
      }
    }
  }, [display, guestWindows, id, shell, shellWindow, availableSubapps, appId]);

  // Chrome draws its own three window buttons. Closing a guest toplevel
  // removes it from the compositor inventory while the engine session stays
  // alive (another window or Chrome's background mode), so each OS window
  // closes from the snapshot instead of only on a session 404. The grace
  // covers a transient surface restart during a DPI or resize change; a fresh
  // snapshot that has the window again cancels it.
  const ownGuestSeenRef = useRef(false);
  const ownCloseTimerRef = useRef<number | null>(null);
  const eventCloseTimerRef = useRef<number | null>(null);
  const ownGuestPresent = guestWindows.some((window) => window.display === display && !window.dialog);
  const closeOwnWindowIfGuestGone = useCallback(() => {
    const api = shellRef.current;
    const win = shellWindowRef.current;
    const request = requestRef.current;
    if (!api || !win || !request) return;
    void fetchStreamWindows(request, id)
      .then((list) => {
        const live = list.filter(window => !window.dialog);
        if (display === 0) {
          // The layout promotes another guest toplevel to display 0 when the
          // primary one closes. Keep the primary OS window until the whole
          // session has no windows left instead of closing it during that
          // handoff.
          if (live.length === 0) api.dispatch({ type: "close-window", id: win.id });
        } else if (!live.some(window => window.display === display)) {
          api.dispatch({ type: "close-window", id: win.id });
        }
      })
      .catch(() => undefined);
  }, [display, id]);
  useEffect(() => {
    if (!active || !shellWindow) return;
    if (ownGuestPresent) {
      ownGuestSeenRef.current = true;
      if (ownCloseTimerRef.current !== null) {
        window.clearTimeout(ownCloseTimerRef.current);
        ownCloseTimerRef.current = null;
      }
      if (eventCloseTimerRef.current !== null) {
        window.clearTimeout(eventCloseTimerRef.current);
        eventCloseTimerRef.current = null;
      }
      return;
    }
    if (!ownGuestSeenRef.current || ownCloseTimerRef.current !== null) return;
    ownCloseTimerRef.current = window.setTimeout(() => {
      ownCloseTimerRef.current = null;
      closeOwnWindowIfGuestGone();
    }, 600);
    return () => {
      if (ownCloseTimerRef.current !== null) {
        window.clearTimeout(ownCloseTimerRef.current);
        ownCloseTimerRef.current = null;
      }
    };
  }, [active, closeOwnWindowIfGuestGone, display, id, ownGuestPresent, shellWindow]);
  useEffect(() => () => {
    if (eventCloseTimerRef.current !== null) window.clearTimeout(eventCloseTimerRef.current);
  }, []);

  // The companion does not close its guest toplevel when it unmounts: a
  // display change, a reconnect, the primary closing or a session teardown all
  // unmount it, and closing the guest there would kill the app's window. The
  // explicit close button goes through ShellContext.closeWindow instead.

  // A resolution change restarts the encoder pipeline and can drop the
  // transport while the server resets its collector. Rebuild the engine client
  // with growing delays; a genuinely gone app just lands back on lost.
  useEffect(() => {
    if (connection !== "lost" || !active || !hasRequest) return;
    const delays = [4000, 12_000, 25_000];
    const attempt = autoRetryRef.current;
    if (attempt >= delays.length) return;
    autoRetryRef.current = attempt + 1;
    const timer = window.setTimeout(reconnect, delays[attempt]);
    return () => window.clearTimeout(timer);
  }, [connection, active, hasRequest, reconnect]);

  // Host-bound actions from the guest (for example "open the native Files
  // app") are queued by the session and drained here. They never carry a
  // credential; the guest only names an app and an optional route.
  useEffect(() => {
    if (!active || !hasRequest || display !== 0) return;
    let stopped = false;
    const poll = async () => {
      const request = requestRef.current;
      if (!request) return;
      try {
        const intents = await fetchStreamIntents(request, id);
        if (stopped) return;
        for (const intent of intents) {
          if (intent.app === "file-picker" && intent.page && /^[a-f0-9]{32}$/.test(intent.page)) {
            setFilePicker(intent.page);
            continue;
          }
          if (intent.app === "file-sync") {
            showToast({
              id: `stream-files-${id}-${intent.page}`, title: t("stream.filesSyncTitle"),
              message: t(intent.page === "conflict" ? "stream.filesSyncConflict" : "stream.filesUnavailable", { title }),
              variant: "warning"
            });
            continue;
          }
          const path = streamIntentPath(intent);
          if (path) shellRef.current?.open(path);
        }
      } catch (error) {
        // A gone session (404/410) is not a transient poll failure: the app
        // left, so the OS window must not stay behind with a dead stream.
        const gone = error instanceof Error && /\b(404|410)\b/.test(error.message);
        if (gone && !stopped) {
          stopped = true;
          window.clearInterval(timer);
          const shell = shellRef.current;
          const windowId = shellWindowRef.current?.id;
          if (!everLiveRef.current && onRelaunch) {
            setConnection("lost");
          } else if (shell && windowId) {
            shell.dispatch({ type: "close-window", id: windowId });
            shell.open("/");
          }
        }
      }
    };
    void poll();
    const timer = window.setInterval(() => { void poll(); }, 1500);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [active, display, hasRequest, id, onRelaunch, t, title]);

  // Keep the host frame usable until the guest can draw its own controls.
  useEffect(() => {
    const shell = shellRef.current;
    const windowId = shellWindowRef.current?.id;
    if (!shell || !windowId) return;
    shell.dispatch({ type: "set-window-chrome", id: windowId, frameless: guestChromeVisible });
    // No reset on unmount: the next stream content (or the closing OS window)
    // owns the flag. A transient unmount during a snapshot renewal must not
    // put a host titlebar back over a guest that draws its own buttons.
  }, [guestChromeVisible, shellWindow?.id]);

  useEffect(() => {
    if (!windowMenu) return;
    const down = (event: PointerEvent) => {
      if (windowMenuRef.current?.contains(event.target as Node)) return;
      setWindowMenu(null);
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === "Escape") setWindowMenu(null);
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key);
    };
  }, [windowMenu]);

  const attachPointer = useCallback(() => {
    const doc = frameRef.current?.contentDocument;
    if (!doc) return;
    const down = (event: PointerEvent) => {
      // A click inside the stream is outside every Shell titlebar menu. The
      // event never bubbles out of the iframe, so ask the parent window to
      // dismiss an open window-state menu explicitly.
      try {
        frameRef.current?.contentWindow?.parent?.dispatchEvent(new CustomEvent("rumahl:dismiss-window-menus"));
      } catch {
        // A cross-origin frame cannot reach the parent; no shell menu to close.
      }
      pointerDownRef.current = { screenX: event.screenX, screenY: event.screenY };
      pointerLastRef.current = { screenX: event.screenX, screenY: event.screenY };
      // Clicks inside the iframe do not bubble to the window section, so the
      // stream must raise its own OS window here like native content does.
      const shell = shellRef.current;
      const window = shellWindowRef.current;
      if (shell && window && shell.state.focusedWindowId !== window.id) {
        shell.dispatch({ type: "focus-window", id: window.id });
        // The address bar follows the focused window, companions included.
        if (window.location) shell.open(window.location);
      }
    };
    const move = (event: PointerEvent) => {
      pointerLastRef.current = { screenX: event.screenX, screenY: event.screenY };
    };
    // The app frame is a same-origin document: its own context menu would be
    // the browser's menu, not rumahl OS. The guest app inside the stream still
    // receives right-clicks as normal input.
    doc.addEventListener("contextmenu", (event) => event.preventDefault(), true);
    doc.addEventListener("pointerdown", down, true);
    doc.addEventListener("pointermove", move, true);
    const release = () => { pointerDownRef.current = null; };
    doc.addEventListener("pointerup", release, true);
    doc.addEventListener("pointercancel", release, true);
  }, []);

  const endDrag = useCallback(() => {
    const drag = dragRef.current;
    const element = drag?.element;
    if (element) {
      if (drag?.live) {
        // The gesture moved the element with a composited transform (move) or
        // by writing geometry directly (resize). Pin the committed rect and let
        // the Shell own it again so no state update animates back.
        element.style.transform = "";
        element.style.left = `${drag.live.x}px`;
        element.style.top = `${drag.live.y}px`;
        element.style.width = `${drag.live.width}px`;
        element.style.height = `${drag.live.height}px`;
      }
      void element.offsetWidth;
      element.closest(".window-position")?.classList.remove("is-dragging");
    }
    if (drag?.live) {
      shellRef.current?.dispatch({ type: "set-window-rect", id: drag.windowId, rect: drag.live });
    }
    dragCleanupRef.current?.();
    dragCleanupRef.current = null;
    dragRef.current = null;
  }, []);

  const moveDrag = useCallback((dx: number, dy: number) => {
    const drag = dragRef.current;
    if (!drag) return;
    if (drag.needsFloat) {
      // Only a real gesture restores a maximized or snapped window; a bare
      // press must not change its placement or floating rect.
      drag.needsFloat = false;
      shellRef.current?.dispatch({ type: "set-window-placement", id: drag.windowId, placement: "floating" });
    }
    if (drag.edges) {
      let { x, y, width, height } = drag;
      if (drag.edges.includes("e")) width = Math.max(320, drag.width + dx);
      if (drag.edges.includes("s")) height = Math.max(240, drag.height + dy);
      if (drag.edges.includes("w")) {
        width = Math.max(320, drag.width - dx);
        x = drag.x + (drag.width - width);
      }
      if (drag.edges.includes("n")) {
        height = Math.max(240, drag.height - dy);
        y = drag.y + (drag.height - height);
      }
      drag.live = { x, y, width, height };
      const element = drag.element;
      if (element) {
        element.style.left = `${x}px`;
        element.style.top = `${y}px`;
        element.style.width = `${width}px`;
        element.style.height = `${height}px`;
      }
      return;
    }
    drag.live = { x: drag.x + dx, y: drag.y + dy, width: drag.width, height: drag.height };
    // Move on the compositor only; the Shell commits the rect on release.
    drag.element!.style.transform = `translate3d(${dx}px, ${dy}px, 0)`;
  }, []);

  const startDrag = useCallback((edges?: string) => {
    const shell = shellRef.current;
    const windowId = shellWindowRef.current?.id;
    const down = pointerDownRef.current;
    if (!shell || !windowId) return;
    const element = [...document.querySelectorAll<HTMLElement>("[data-window-id]")]
      .find((candidate) => candidate.dataset.windowId === windowId);
    if (!element) return;
    const shellWindow = shellWindowRef.current;
    const elementRect = element.getBoundingClientRect();
    // A maximized or snapped OS window covers the desktop. A guest gesture
    // starts from its last floating rect, not from the covered geometry;
    // otherwise a click that only reports move_started would overwrite the
    // floating rect and Restore could never bring the window back.
    const floating = shellWindow?.placement === undefined || shellWindow.placement === "floating";
    const base = !floating && shellWindow?.rect ? shellWindow.rect : {
      x: elementRect.left,
      y: elementRect.top,
      width: elementRect.width,
      height: elementRect.height
    };
    dragRef.current = {
      windowId,
      guestOffset: down ? null : { x: 0, y: 0 },
      x: base.x,
      y: base.y,
      width: base.width,
      height: base.height,
      ...(edges ? { edges } : {}),
      ...(floating ? {} : { needsFloat: true }),
      element,
      live: null
    };
    element.closest(".window-position")?.classList.add("is-dragging");
    if (!down) return;
    const frameWindow = frameRef.current?.contentWindow;
    const frameDoc = frameRef.current?.contentDocument;
    const move = (event: PointerEvent) => {
      moveDrag(event.screenX - down.screenX, event.screenY - down.screenY);
    };
    const up = () => endDrag();
    const cleanup = () => {
      frameWindow?.removeEventListener("pointermove", move, true);
      frameWindow?.removeEventListener("pointerup", up, true);
      frameDoc?.removeEventListener("pointerup", up, true);
      window.removeEventListener("pointermove", move, true);
      window.removeEventListener("pointerup", up, true);
    };
    frameWindow?.addEventListener("pointermove", move, true);
    frameWindow?.addEventListener("pointerup", up, true);
    frameDoc?.addEventListener("pointerup", up, true);
    window.addEventListener("pointermove", move, true);
    window.addEventListener("pointerup", up, true);
    dragCleanupRef.current = cleanup;
    // The bridge event can arrive after a fast drag already moved the pointer.
    // Catch up to the last observed position so the OS window follows the
    // gesture instead of waiting for a move event that has already happened.
    const last = pointerLastRef.current;
    if (last && (Math.abs(last.screenX - down.screenX) + Math.abs(last.screenY - down.screenY)) >= 3) {
      moveDrag(last.screenX - down.screenX, last.screenY - down.screenY);
    }
  }, [endDrag, moveDrag]);

  // Anchor the native menu over the streamed control. The guest reports a
  // normalized position inside its display; the video is letterboxed and
  // scaled inside the iframe, so resolve it against the video rect now.
  const openWindowMenu = useCallback((x: number, y: number) => {
    const surface = surfaceRef.current?.getBoundingClientRect();
    if (!surface) {
      setWindowMenu({ x, y, left: 8, top: 8 });
      return;
    }
    const iframe = frameRef.current;
    const frame = iframe?.getBoundingClientRect();
    const video = iframe?.contentDocument?.querySelector("video");
    const rect = video?.getBoundingClientRect();
    const offsetX = (frame?.left ?? surface.left) - surface.left;
    const offsetY = (frame?.top ?? surface.top) - surface.top;
    const width = rect?.width || surface.width;
    const height = rect?.height || surface.height;
    const left = Math.max(8, Math.min(offsetX + (rect?.left ?? 0) + x * width, surface.width - 96));
    const top = Math.max(8, Math.min(offsetY + (rect?.top ?? 0) + y * height, surface.height - 60));
    setWindowMenu({ x, y, left, top });
  }, []);

  useEffect(() => {
    if (!active || !hasRequest || !windowBridge) return;
    let stopped = false;
    const apply = (event: StreamWindowEvent) => {
      if (event.kind === "window_menu" && event.x !== undefined && event.y !== undefined) {
        const shell = shellRef.current;
        const window = shellWindowRef.current;
        if (windowButtonBehavior !== "menu" && shell && window) {
          setWindowMenu(null);
          if (windowButtonBehavior === "fullscreen") {
            shell.dispatch({ type: "set-window-fullscreen", id: window.id, fullscreen: !window.fullscreen });
          } else {
            const restore = window.fullscreen || window.placement === "maximized";
            if (window.fullscreen) shell.dispatch({ type: "set-window-fullscreen", id: window.id, fullscreen: false });
            shell.dispatch({ type: "set-window-placement", id: window.id, placement: restore ? "floating" : "maximized" });
          }
          return;
        }
        openWindowMenu(event.x, event.y);
      }
      if (event.kind === "focus_changed") void syncFocusedWindow(event.id);
      if (event.kind === "move_started") startDrag();
      else if (event.kind === "move_delta") {
        const offset = dragRef.current?.guestOffset;
        if (offset && event.x !== undefined && event.y !== undefined) {
          offset.x += event.x;
          offset.y += event.y;
          moveDrag(offset.x, offset.y);
        }
      } else if (event.kind === "move_ended") endDrag();
      else if (event.kind === "resize_started") startDrag(event.edges);
      else if (event.kind === "resize_ended") endDrag();
      else if (event.kind === "minimize") {
        const shell = shellRef.current;
        const window = shellWindowRef.current;
        if (!shell || !window || event.value === undefined || window.minimized === event.value) return;
        shell.dispatch({ type: "toggle-minimize", id: window.id });
      } else if (event.kind === "maximize") {
        const shell = shellRef.current;
        const window = shellWindowRef.current;
        if (!shell || !window || event.value === undefined) return;
        // Maximizing a minimized OS window must bring it back first.
        if (event.value && window.minimized) {
          shell.dispatch({ type: "toggle-minimize", id: window.id });
        }
        shell.dispatch({
          type: "set-window-placement",
          id: window.id,
          placement: event.value ? "maximized" : "floating"
        });
      } else if (event.kind === "toggle_maximize") {
        const shell = shellRef.current;
        const window = shellWindowRef.current;
        if (!shell || !window) return;
        if (window.fullscreen) {
          shell.dispatch({ type: "set-window-fullscreen", id: window.id, fullscreen: false });
          shell.dispatch({ type: "set-window-placement", id: window.id, placement: "floating" });
        } else {
          shell.dispatch({
            type: "set-window-placement",
            id: window.id,
            placement: window.placement === "maximized" ? "floating" : "maximized"
          });
        }
      } else if (event.kind === "fullscreen") {
        const shell = shellRef.current;
        const window = shellWindowRef.current;
        if (!shell || !window || event.value === undefined) return;
        shell.dispatch({ type: "set-window-fullscreen", id: window.id, fullscreen: event.value });
      } else if (event.kind === "window_closed") {
        // An explicit destroy is not a snapshot blip, so confirm and close the
        // OS window quickly instead of waiting for the one-second inventory
        // poll plus its grace. The snapshot check keeps a toplevel that is
        // recreated during a resize or DPI change from taking the window down.
        if (eventCloseTimerRef.current !== null) window.clearTimeout(eventCloseTimerRef.current);
        eventCloseTimerRef.current = window.setTimeout(() => {
          eventCloseTimerRef.current = null;
          closeOwnWindowIfGuestGone();
        }, 250);
      }
    };
    // The guest event stream stays independent of the video connection.
    // The guest bridge numbers outputs from zero; the companion is opened as
    // Selkies display N, so its OS/window channel must ask for guest N - 1.
    // `display` is already the guest output index (the window route stores
    // the Selkies number and InstalledAppHost converts it back). The primary
    // must not drain a companion's events off the shared queue.
    const source = new EventSource(`${streamFramePath(id)}window-events?display=${display}`);
    source.onmessage = (message) => {
      if (stopped) return;
      try {
        for (const event of parseStreamWindowEventsPayload(JSON.parse(message.data))) apply(event);
      } catch {
        /* an invalid event is ignored, never allowed to tear down the stream */
      }
    };
    return () => {
      stopped = true;
      source.close();
      endDrag();
    };
  }, [active, appId, closeOwnWindowIfGuestGone, display, hasRequest, id, windowBridge, startDrag, endDrag, moveDrag, openWindowMenu, syncFocusedWindow, windowButtonBehavior]);

  useEffect(() => {
    const update = () => setDomFullscreen(document.fullscreenElement === surfaceRef.current);
    document.addEventListener("fullscreenchange", update);
    return () => document.removeEventListener("fullscreenchange", update);
  }, []);

  const applyTheme = useCallback(() => {
    applyStreamTheme(frameRef.current, readShellTheme(tokens as Record<string, string>));
    applyStreamChrome(frameRef.current);
  }, [tokens]);

  // Hidden engine diagnostics: Ctrl+Alt+Shift+D with this stream focused.
  // Developer mode and the device-local switch in Settings → System both have
  // to be on. The shell window listener covers the desktop chrome; the engine
  // page owns the stream's keyboard focus, so the shortcut is also installed
  // into its input context (see bindStreamDebugShortcut).
  useEffect(() => {
    if (!active || !canDebug) {
      setDebugOpen(false);
      return;
    }
    const toggle = (event: KeyboardEvent) => {
      if (!event.ctrlKey || !event.altKey || !event.shiftKey || event.code !== "KeyD") return;
      const shell = shellRef.current;
      const id = shellWindowRef.current?.id;
      if (!shell || !id || shell.state.focusedWindowId !== id) return;
      event.preventDefault();
      event.stopPropagation();
      setDebugOpen((open) => !open);
    };
    window.addEventListener("keydown", toggle, true);
    return () => window.removeEventListener("keydown", toggle, true);
  }, [active, canDebug]);

  useEffect(() => {
    if (!active || !canDebug) return;
    return bindStreamDebugShortcut(frameRef, () => setDebugOpen((open) => !open));
  }, [active, canDebug, frameUrl]);

  // A WebRTC media path can fail while signaling stays up (a blocked UDP
  // route, for example). The engine client then offers WebSockets for this
  // page; remember that for this tab and remount on the proven transport.
  // Other devices keep their own choice.
  useEffect(() => {
    if (!frameUrl) return;
    const onTransportAdvice = (event: MessageEvent) => {
      if (event.source !== frameRef.current?.contentWindow) return;
      if (event.origin !== window.location.origin) return;
      const data = event.data as { type?: unknown; offer?: unknown } | null;
      if (data?.type !== "transportAdvice" || data.offer !== "websockets") return;
      writeDeviceTransport("websockets");
      applyStreamTransport(frameUrl, "websockets");
      transportRef.current = "websockets";
      reconnect();
    };
    window.addEventListener("message", onTransportAdvice);
    return () => window.removeEventListener("message", onTransportAdvice);
  }, [frameUrl, reconnect]);

  // A WebRTC attempt can also stall before the client reaches its own advice
  // path (signaling retries, a slow ICE start). If no frame is painted after a
  // grace period, this tab returns to WebSockets; another device is unaffected.
  useEffect(() => {
    if (!active || !frameUrl || transportRef.current !== "webrtc") return;
    let stopped = false;
    const timer = window.setTimeout(() => {
      if (stopped) return;
      const video = frameRef.current?.contentDocument?.querySelector<HTMLVideoElement>("video");
      if (video && video.readyState >= 2 && video.videoWidth > 0) return;
      writeDeviceTransport("websockets");
      applyStreamTransport(frameUrl, "websockets");
      transportRef.current = "websockets";
      reconnect();
    }, 30_000);
    return () => {
      stopped = true;
      window.clearTimeout(timer);
    };
  }, [active, frameUrl, generation, reconnect]);

  const subapps = appId ? inventory[appId] ?? [] : [];
  const search = new URLSearchParams(windowLocation?.split("?")[1]?.split("#")[0]);
  const subapp = readRuntimeSubappLaunch(search);
  const subappTarget = subapp?.id;
  const subappLaunch = subapp?.nonce;
  const lastSubapp = useRef<string | null>(null);
  const acknowledgedStartup = useRef<string | null>(null);
  useEffect(() => {
    if (!active || !request || !appId || !subappOwner || display !== 0) return;
    let stopped = false;
    async function refresh() {
      try {
        const response = await request!(`${streamFramePath(id)}subapps`, { cache: "no-store" });
        if (!response.ok || stopped) return;
        const value = await response.json() as { apps?: unknown; ready?: boolean };
        if (!stopped && value.ready) publishRuntimeSubapps(subappOwner!, appId!, value.apps);
      } catch { /* Keep previously discovered shortcuts when the stream reconnects. */ }
    }
    void refresh();
    const timer = window.setInterval(() => { void refresh(); }, 2800);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [active, request, id, appId, subappOwner, display]);

  useEffect(() => {
    if (!subappTarget) lastSubapp.current = null;
    if (!active || !hasRequest || display !== 0 || !subappTarget) return;
    const key = `${subappTarget}:${subappLaunch ?? ""}`;
    if (key === lastSubapp.current) return;
    if (startupSubapp?.id === subappTarget && startupSubapp.nonce === subappLaunch && acknowledgedStartup.current !== id) {
      acknowledgedStartup.current = id;
      lastSubapp.current = key;
      return;
    }
    const own = shellWindowRef.current;
    if (own?.runtimeSubappId === subappTarget) {
      lastSubapp.current = key;
      return;
    }
    const existing = shellRef.current?.state.windows.find(window =>
      window.id !== own?.id && window.streamId === id && window.runtimeSubappId === subappTarget);
    if (existing?.location) {
      lastSubapp.current = key;
      if (own && appId && own.runtimeSubappId && own.runtimeSubappId !== subappTarget) {
        const canonical = runtimeSubappPath(appId, own.runtimeSubappId);
        if (own.location !== canonical) shellRef.current?.dispatch({ type: "set-window-location", id: own.id, location: canonical });
        const ownTitle = availableSubapps?.find(item => item.id === own.runtimeSubappId)?.title;
        if (ownTitle && own.title !== ownTitle) shellRef.current?.dispatch({ type: "set-window-title", id: own.id, title: ownTitle });
      }
      shellRef.current?.dispatch({ type: "focus-window", id: existing.id });
      shellRef.current?.open(existing.location);
      return;
    }
    const controller = new AbortController();
    let attempts = 0;
    let timer: ReturnType<typeof setTimeout>;
    async function launch() {
      try {
        const response = await requestRef.current?.(`${streamFramePath(id)}subapps`, {
          method: "POST", credentials: "same-origin", signal: controller.signal,
          headers: { "Content-Type": "application/json" }, body: JSON.stringify({ app: subappTarget })
        });
        if (controller.signal.aborted) return;
        if (response?.ok) {
          lastSubapp.current = key;
          return;
        }
      } catch { /* The runtime may still be starting. */ }
      if (!controller.signal.aborted && ++attempts < 16) timer = setTimeout(() => { void launch(); }, 1100);
      else if (!controller.signal.aborted) showToast({
        id: `stream-subapp-${id}`, title: t("stream.subapps"), message: t("stream.subappUnavailable"), variant: "warning"
      });
    }
    void launch();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [active, hasRequest, display, id, subappTarget, subappLaunch, startupSubapp, appId, availableSubapps, t]);

  const postStreamDrag = useCallback(async (body: Record<string, unknown>) => {
    const current = requestRef.current;
    if (!current) return null;
    const response = await current(`${streamFramePath(id)}drag`, {
      method: "POST",
      credentials: "same-origin",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!response.ok) throw new Error("unavailable");
    return await response.json() as { token?: string; accepted?: boolean; action?: string };
  }, [id]);

  const sendDragMove = useCallback(async (session: StreamDragSession) => {
    const token = session.token;
    const point = session.pending;
    if (!token || !point || session.cancelled || session.moving) return;
    session.pending = undefined;
    session.moving = true;
    try {
      const state = await postStreamDrag({ phase: "move", token, x: point.x, y: point.y });
      if (!session.cancelled && state && typeof state.accepted === "boolean") {
        session.effect = streamDropEffect(state.action, state.accepted);
      }
    } catch {
      /* A transient miss is retried by the next dragover event. */
    } finally {
      session.moving = false;
      if (session.pending && !session.cancelled) void sendDragMove(session);
    }
  }, [postStreamDrag]);

  const queueDragMove = useCallback((session: StreamDragSession, x: number, y: number) => {
    session.pending = { x, y };
    if (session.token && !session.moving) void sendDragMove(session);
  }, [sendDragMove]);

  const cancelStreamDrag = useCallback((session: StreamDragSession | null = dragSessionRef.current) => {
    if (!session || session.cancelled) return;
    session.cancelled = true;
    if (dragSessionRef.current === session) dragSessionRef.current = null;
    if (dragLeaveTimerRef.current !== null) {
      window.clearTimeout(dragLeaveTimerRef.current);
      dragLeaveTimerRef.current = null;
    }
    if (session.token) void postStreamDrag({ phase: "cancel", token: session.token }).catch(() => undefined);
  }, [postStreamDrag]);

  const beginStreamDrag = useCallback((item: Extract<NonNullable<ReturnType<typeof currentOsDrag>>, { kind: "file" }>, x: number, y: number) => {
    const session: StreamDragSession = {
      id: item.id, effect: "copy", moving: false, lastOverAt: Date.now(), cancelled: false, dropping: false, failed: false,
    };
    session.start = (async () => {
      try {
        const reply = await postStreamDrag({ phase: "start", itemId: item.id, display, x, y });
        if (!reply || typeof reply.token !== "string") throw new Error("invalid drag token");
        if (session.cancelled) {
          void postStreamDrag({ phase: "cancel", token: reply.token }).catch(() => undefined);
          return null;
        }
        session.token = reply.token;
        if (session.pending) void sendDragMove(session);
        return reply.token;
      } catch {
        session.failed = true;
        return null;
      }
    })();
    dragSessionRef.current = session;
    return session;
  }, [display, postStreamDrag, sendDragMove]);

  const streamDragPoint = useCallback((clientX: number, clientY: number, insideFrame: boolean) => {
    const frame = frameRef.current?.getBoundingClientRect();
    if (!frame || frame.width <= 0 || frame.height <= 0) return null;
    const pageX = clientX + (insideFrame ? frame.left : 0);
    const pageY = clientY + (insideFrame ? frame.top : 0);
    return {
      x: Math.min(1, Math.max(0, (pageX - frame.left) / frame.width)),
      y: Math.min(1, Math.max(0, (pageY - frame.top) / frame.height)),
    };
  }, []);

  const dragOverStream = useCallback((event: DragEvent, insideFrame: boolean) => {
    if (!event.dataTransfer || !hasOsFileDrag(event.dataTransfer)) return false;
    event.preventDefault();
    if (insideFrame) event.stopImmediatePropagation();
    const point = streamDragPoint(event.clientX, event.clientY, insideFrame);
    if (!point) {
      event.dataTransfer.dropEffect = "none";
      return true;
    }
    const dragged = currentOsDrag() ?? readOsDrag(event.dataTransfer);
    let session = dragSessionRef.current;
    if (!session || (dragged && session.id !== dragged.id) || (!dragged && session.id !== currentOsDrag()?.id && !session.id)) {
      if (session) cancelStreamDrag(session);
      if (!dragged || dragged.kind !== "file") {
        event.dataTransfer.dropEffect = "none";
        return true;
      }
      session = beginStreamDrag(dragged, point.x, point.y);
    }
    session.lastOverAt = Date.now();
    queueDragMove(session, point.x, point.y);
    event.dataTransfer.dropEffect = session.failed ? "none" : session.token ? session.effect : "copy";
    return true;
  }, [beginStreamDrag, cancelStreamDrag, queueDragMove, streamDragPoint]);

  const scheduleDragLeaveCheck = useCallback(() => {
    if (dragLeaveTimerRef.current !== null) window.clearTimeout(dragLeaveTimerRef.current);
    dragLeaveTimerRef.current = window.setTimeout(() => {
      dragLeaveTimerRef.current = null;
      const session = dragSessionRef.current;
      if (!session || session.dropping) return;
      if (Date.now() - session.lastOverAt > 80) cancelStreamDrag(session);
    }, 110);
  }, [cancelStreamDrag]);

  const dropOnStream = useCallback((event: DragEvent, insideFrame: boolean) => {
    if (!event.dataTransfer || !hasOsFileDrag(event.dataTransfer)) return false;
    event.preventDefault();
    if (insideFrame) event.stopImmediatePropagation();
    const point = streamDragPoint(event.clientX, event.clientY, insideFrame);
    const dragged = currentOsDrag() ?? readOsDrag(event.dataTransfer);
    let session = dragSessionRef.current;
    if ((!session || (dragged && session.id !== dragged.id)) && dragged?.kind === "file" && point) {
      if (session) cancelStreamDrag(session);
      session = beginStreamDrag(dragged, point.x, point.y);
    }
    if (!session || !point) return true;
    dragSessionRef.current = null;
    session.dropping = true;
    if (dragLeaveTimerRef.current !== null) {
      window.clearTimeout(dragLeaveTimerRef.current);
      dragLeaveTimerRef.current = null;
    }
    void (async () => {
      const token = session.token ?? await session.start;
      if (!token) {
        if (!session.cancelled) showToast({ id: `stream-drop-${id}`, title: t("stream.filesSyncTitle"), message: t("stream.dropUnavailable", { title }), variant: "warning" });
        return;
      }
      try {
        const result = await postStreamDrag({ phase: "drop", token, x: point.x, y: point.y });
        if (result?.accepted) {
          showToast({ id: `stream-drop-${id}`, title: t("stream.filesSyncTitle"), message: t("stream.dropOpened", { title }), variant: "success" });
        }
      } catch {
        showToast({ id: `stream-drop-${id}`, title: t("stream.filesSyncTitle"), message: t("stream.dropUnavailable", { title }), variant: "warning" });
      } finally {
        clearOsDrag();
      }
    })();
    return true;
  }, [beginStreamDrag, cancelStreamDrag, id, postStreamDrag, streamDragPoint, t, title]);

  useEffect(() => {
    const cancel = () => cancelStreamDrag();
    window.addEventListener("dragend", cancel, true);
    window.addEventListener("blur", cancel);
    return () => {
      window.removeEventListener("dragend", cancel, true);
      window.removeEventListener("blur", cancel);
      cancelStreamDrag();
      if (dragLeaveTimerRef.current !== null) {
        window.clearTimeout(dragLeaveTimerRef.current);
        dragLeaveTimerRef.current = null;
      }
    };
  }, [cancelStreamDrag]);

  useEffect(() => {
    const frame = frameRef.current;
    if (!frame) return;
    let document: Document | null = null;
    const over = (event: DragEvent) => { dragOverStream(event, true); };
    const drop = (event: DragEvent) => { dropOnStream(event, true); };
    const leave = () => { scheduleDragLeaveCheck(); };
    const unbind = () => {
      document?.removeEventListener("dragover", over, true);
      document?.removeEventListener("drop", drop, true);
      document?.removeEventListener("dragleave", leave, true);
    };
    const attach = () => {
      unbind();
      document = frame.contentDocument;
      document?.addEventListener("dragover", over, true);
      document?.addEventListener("drop", drop, true);
      document?.addEventListener("dragleave", leave, true);
    };
    frame.addEventListener("load", attach);
    attach();
    return () => {
      frame.removeEventListener("load", attach);
      unbind();
    };
  }, [frameUrl, generation, dragOverStream, dropOnStream, scheduleDragLeaveCheck]);

  async function shareFiles(directory: boolean) {
    if (!request || filePicker) return;
    try {
      const response = await request(`${streamFramePath(id)}file-picker/share`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ directory })
      });
      if (!response.ok) throw new Error("unavailable");
      const result: unknown = await response.json();
      if (!result || typeof result !== "object" || !("request" in result) ||
        typeof result.request !== "string" || !/^[a-f0-9]{32}$/.test(result.request)) throw new Error("invalid");
      setFilePicker(result.request);
    } catch {
      showToast({ id: `stream-share-${id}`, title: t("stream.filesSyncTitle"), message: t("stream.filesUnavailable", { title }), variant: "warning" });
    }
  }

  const filesMenu = { id: "linux-files", label: t("files.title") };
  const windowActionsMenu = { id: "linux-window", label: t("menubar.window") };
  const subappsMenu = { id: "linux-subapps", label: t("stream.subapps") };
  const desktopMenu = { id: "linux-subapp-desktop", label: t("stream.subappsDesktop") };
  useRegisterTopbarActions(active && request ? [
    { id: "share-files", label: t("stream.shareFiles"), menu: filesMenu, disabled: !!filePicker, onSelect: () => void shareFiles(false) },
    { id: "share-folder", label: t("stream.shareFolder"), menu: filesMenu, disabled: !!filePicker, onSelect: () => void shareFiles(true) },
    { id: "fullscreen", menu: windowActionsMenu, label: t(shellWindow?.fullscreen ? "window.exitFullscreen" : "window.menuFullscreen"),
      disabled: !shellWindow, onSelect: () => {
        if (shellWindow) shell?.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: !shellWindow.fullscreen });
      } },
    { id: "maximize", menu: windowActionsMenu, label: t(shellWindow?.placement === "maximized" ? "window.menuRestore" : "window.menuMaximize"),
      disabled: !shellWindow || shellWindow.fullscreen === true, onSelect: () => {
        if (shellWindow) shell?.dispatch({ type: "set-window-placement", id: shellWindow.id, placement: shellWindow.placement === "maximized" ? "floating" : "maximized" });
      } },
    { id: "minimize", menu: windowActionsMenu, label: t("window.minimize", { title }),
      disabled: !shellWindow, onSelect: () => {
        if (!shellWindow || !shell) return;
        shell.dispatch({ type: "toggle-minimize", id: shellWindow.id });
        shell.open("/");
      } },
    { id: "reconnect", menu: windowActionsMenu, label: t("stream.reconnect"), onSelect: reconnect },
    ...subapps.flatMap(child => appId && subappOwner ? [
      { id: `open-${child.id}`, menu: subappsMenu, label: child.title,
        ...(child.icon ? {
          iconKey: `${child.icon.length}:${child.icon.slice(0, 24)}:${child.icon.slice(-24)}`,
          icon: <img className="menubar__app-icon" src={`data:image/png;base64,${child.icon}`} alt="" aria-hidden="true" />
        } : {}),
        onSelect: () => {
          shell?.open(`${runtimeSubappPath(appId, child.id)}&launch=${Date.now()}`);
        } },
      { id: `pin-${child.id}`, menu: desktopMenu, label: child.title,
        ...(child.icon ? {
          iconKey: `${child.icon.length}:${child.icon.slice(0, 24)}:${child.icon.slice(-24)}`,
          icon: <img className="menubar__app-icon" src={`data:image/png;base64,${child.icon}`} alt="" aria-hidden="true" />
        } : {}),
        selection: { role: "menuitemcheckbox" as const, checked: child.pinned },
        onSelect: () => pinRuntimeSubapp(subappOwner, appId, child.id, !child.pinned) }
    ] : [])
  ] : null);

  // The host picker stays mounted while the stream video reconnects.
  const picker = filePicker && request && active ? <StreamFilePicker key={filePicker} request={request}
    streamId={id} pickerId={filePicker} application={title} onClose={closeFilePicker} /> : null;

  if (!active) {
    return <StreamState icon={<WindowStackIcon />} title={t("stream.alreadyOpen", { title })} body={t("stream.alreadyOpenHelp", { title })}>
      <Button variant="secondary" onClick={() => setClaimRetry((value) => value + 1)}>{t("stream.retry")}</Button>
      {onRelaunch ? <Button variant="primary" onClick={onRelaunch}>{t("stream.restartApp")}</Button> : null}
    </StreamState>;
  }

  if (!request) {
    return <StreamState icon={<WarningTriangleIcon />} title={t("stream.unavailableTitle", { title })} body={t("stream.unavailable")} />;
  }

  if (!frameUrl) {
    if (lastFrame) {
      return <>{picker}<div className="stream-surface">
        <img className="stream-last-frame" src={lastFrame} alt="" aria-hidden="true" draggable={false} />
        {connection === "lost" ? <div className="stream-connection stream-connection--lost" role="alert">
          <span className="stream-connection__icon" aria-hidden="true"><WarningTriangleIcon /></span>
          <div className="stream-connection__copy">
            <strong>{t("stream.lostTitle", { title })}</strong>
            <span>{t("stream.lostHelpShort", { title })}</span>
          </div>
          <Button size="sm" variant="primary" onClick={reconnect}>{t("stream.reconnect")}</Button>
        </div> : <div className="stream-connection stream-connection--status is-reconnecting" role="status">
          <span className="stream-connection__icon" aria-hidden="true"><span className="stream-connection__spinner" /></span>
          <div className="stream-connection__copy">
            <strong>{t("stream.reconnecting")}</strong>
            <span>{t("stream.connecting")}</span>
          </div>
        </div>}
      </div></>;
    }
    if (connection === "lost") {
      return <>{picker}<StreamState icon={<WarningTriangleIcon />} title={t("stream.lostTitle", { title })} body={t("stream.lostHelp", { title })}>
        <Button variant="primary" onClick={reconnect}>{t("stream.reconnect")}</Button>
      </StreamState></>;
    }
    return <>{picker}<StreamLoading title={title} icon={loadingIcon} label={connectingLabel} detail={connectingDetail} /></>;
  }

  return <>{picker}<div className={fullscreen ? "stream-surface is-fullscreen" : "stream-surface"} ref={surfaceRef}
    onDragOver={event => { dragOverStream(event.nativeEvent, false); }}
    onDragLeave={() => { scheduleDragLeaveCheck(); }}
    onDrop={event => {
      event.stopPropagation();
      dropOnStream(event.nativeEvent, false);
    }}>
    {lastFrame && (!framePainted || connection !== "live") ? <img className="stream-last-frame" src={lastFrame} alt="" aria-hidden="true" draggable={false} /> : null}
    <iframe
      key={`${id}:${generation}`}
      allow="autoplay; fullscreen; clipboard-read; clipboard-write"
      allowFullScreen
      className="stream-frame"
      onLoad={() => { setConnection("connecting"); applyTheme(); attachPointer(); }}
      onContextMenu={(event) => event.preventDefault()}
      ref={frameRef}
      referrerPolicy="no-referrer"
      sandbox="allow-scripts allow-same-origin allow-downloads allow-pointer-lock"
      src={`${frameUrl}?socket_worker=false${display > 0 ? `#display${display + 1}` : "#rumahl"}`}
      title={title}
    />

    {!framePainted ? <div className={`stream-veil${lastFrame ? " has-still-frame" : ""}`}>
      {lastFrame ? null : connection === "lost" || firstFrameTimedOut
        ? <StreamState icon={<WarningTriangleIcon />} title={t("stream.lostTitle", { title })} body={t("stream.lostHelp", { title })}>
            <Button onClick={onRelaunch ?? reconnect}>{t(onRelaunch ? "apps.retry" : "stream.reconnect")}</Button>
          </StreamState>
        : <StreamLoading title={title} icon={loadingIcon} label={connectingLabel} detail={connectingDetail} />}
    </div> : null}

    {debugOpen ? <StreamDebug frameRef={frameRef} session={id} display={display} connection={connection}
      frameUrl={frameUrl} windows={guestWindows} shellWindow={shellWindow}
      onReconnect={reconnect} onClose={() => setDebugOpen(false)} /> : null}

    {connection === "lost" && (framePainted || lastFrame) ? <div className="stream-connection stream-connection--lost" role="alert">
      <span className="stream-connection__icon" aria-hidden="true"><WarningTriangleIcon /></span>
      <div className="stream-connection__copy">
        <strong>{t("stream.lostTitle", { title })}</strong>
        <span>{t("stream.lostHelpShort", { title })}</span>
      </div>
      <Button size="sm" variant="primary" onClick={reconnect}>{t("stream.reconnect")}</Button>
    </div> : connectionNotice ? <div
      className={`stream-connection stream-connection--status${connectionNotice === "reconnecting" ? " is-reconnecting" : ""}`}
      role="status"
      aria-live="polite"
    >
      <span className="stream-connection__icon" aria-hidden="true">
        {connectionNotice === "connected"
          ? <svg viewBox="0 0 20 20" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M4 10.5l4 4L16.5 6" /></svg>
          : <span className="stream-connection__spinner" />}
      </span>
      <div className="stream-connection__copy">
        <strong>{connectionNotice === "connected" ? t("stream.connected") : t("stream.reconnecting")}</strong>
        <span>{connectionNotice === "connected" ? title : t("stream.connecting")}</span>
      </div>
    </div> : null}

    {windowButtonBehavior === "menu" && windowMenu && shellWindow ? (() => {
      const dispatch = (action: "restore" | "maximize" | "fullscreen" | "exit-fullscreen") => {
        const shell = shellRef.current;
        if (!shell) return;
        setWindowMenu(null);
        if (action === "fullscreen") {
          shell.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: true });
          return;
        }
        shell.dispatch({ type: "set-window-fullscreen", id: shellWindow.id, fullscreen: false });
        if (action === "exit-fullscreen") return;
        shell.dispatch({ type: "set-window-placement", id: shellWindow.id, placement: action === "maximize" ? "maximized" : "floating" });
      };
      const item = (label: string, icon: ReactNode, action: "restore" | "maximize" | "fullscreen" | "exit-fullscreen") =>
        <button type="button" role="menuitem" aria-label={label} title={label} onClick={() => dispatch(action)}>{icon}</button>;
      return <div className="window-state-menu stream-native-menu" ref={windowMenuRef} role="menu"
        data-menu-x={windowMenu.x} data-menu-y={windowMenu.y}
        style={{ position: "absolute", left: windowMenu.left, top: windowMenu.top, right: "auto", zIndex: 40 }}>
        {shellWindow.fullscreen ? <>
          {item(t("window.menuRestore"), <WindowRestoreIcon aria-hidden="true" />, "restore")}
          {item(t("window.exitFullscreen"), <WindowExitFullscreenIcon aria-hidden="true" />, "exit-fullscreen")}
        </> : shellWindow.placement === "maximized" ? <>
          {item(t("window.menuRestore"), <WindowRestoreIcon aria-hidden="true" />, "restore")}
          {item(t("window.menuFullscreen"), <WindowFullscreenIcon aria-hidden="true" />, "fullscreen")}
        </> : <>
          {item(t("window.menuMaximize"), <WindowMaximizeIcon aria-hidden="true" />, "maximize")}
          {item(t("window.menuFullscreen"), <WindowFullscreenIcon aria-hidden="true" />, "fullscreen")}
        </>}
      </div>;
    })() : null}
  </div></>;
}

export function StreamLoading({ title, icon, label, detail }: { title: string; icon?: ReactNode; label: string; detail?: string | undefined }) {
  return <div className="stream-surface stream-surface--loading">
    <div className="stream-loading">
      <div className="stream-loading__icon" data-app-icon aria-hidden="true">{icon ?? <DesktopIcon />}</div>
      <h2>{title}</h2>
      <div role="status">
        <p>{label}</p>
        {detail ? <p className="stream-loading__detail">{detail}</p> : null}
      </div>
      <span className="stream-loading__bar" aria-hidden="true" />
    </div>
  </div>;
}

function StreamState({ icon, title, body, children }: {
  icon: ReactNode;
  title: string;
  body: string;
  children?: ReactNode;
}) {
  return <div className="stream-surface stream-surface--state">
    <section className="route-failure" role="alert">
      <div className="route-failure__content">
        <div className="route-failure__icon" aria-hidden="true">{icon}</div>
        <div><h2>{title}</h2><p>{body}</p></div>
        {children ? <div className="route-failure__actions">{children}</div> : null}
      </div>
    </section>
  </div>;
}
