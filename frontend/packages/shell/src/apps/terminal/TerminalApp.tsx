import { useEffect, useId, useRef, useState } from "react";
import { Button, ContextMenu, IconButton, useContextMenu, type ContextMenuEntry } from "@rumahl/ui/components";
import { useOsMode } from "../../preferences/OsMode";
import { browserProfile } from "../../preferences/storage";
import { useI18n } from "../../i18n";
import { UnavailablePage } from "../../pages/UnavailablePage";
import { ClearIcon, CopyIcon, PasteIcon, SelectAllIcon, SettingsIcon, ShieldIcon, TerminalIcon, WindowCloseIcon } from "../../icons";
import { readClipboardText, writeClipboardText } from "../clipboard";
import { createPortal } from "react-dom";
import { useAppTopbarHost } from "../../components/ProtectedWindow";
import { useShell } from "../../shell/ShellContext";
import {
  terminalGlassMaterial,
  terminalSurface,
  terminalXtermTheme,
  useTerminalPreferences,
  type TerminalPreferences,
} from "./terminal-preferences";
import { useGlassElementHost } from "../../glass-engine/useGlassEngine";
import type { Terminal } from "@xterm/xterm";
import "./terminal.css";

type Session = { kind: "sandbox" | "native" };

const MAX_TABS = 6;
type Tab = { id: number; profile: Session["kind"]; kind: Session["kind"] | null };

// xterm.js injects its theme and measuring styles at runtime without a nonce.
// The shell document uses a strict nonce-based style CSP, so those style
// elements would be ignored (hiding the cursor and colours) unless they carry
// the page nonce before they are attached.
let styleNonceOwners = 0;
let restoreCreateElement: (() => void) | null = null;
function keepXtermStylesNonce() {
  styleNonceOwners += 1;
  if (styleNonceOwners === 1) {
    const pageNonce = document.querySelector<HTMLElement>("style[nonce]")?.nonce
      || document.querySelector<HTMLScriptElement>("script[nonce]")?.nonce || "";
    if (pageNonce) {
      const original = document.createElement.bind(document);
      const patched = ((name: string, options?: ElementCreationOptions) => {
        const element = original(name, options);
        if (name.toLowerCase() === "style") (element as HTMLElement).nonce = pageNonce;
        return element;
      }) as typeof document.createElement;
      document.createElement = patched;
      restoreCreateElement = () => {
        if (document.createElement === patched) document.createElement = original;
        restoreCreateElement = null;
      };
    }
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    styleNonceOwners -= 1;
    if (styleNonceOwners === 0) restoreCreateElement?.();
  };
}

export function TerminalApp() {
  const { terminalAvailable } = useOsMode();
  return terminalAvailable ? <TerminalWorkspace /> : <UnavailablePage />;
}

function TerminalWorkspace() {
  const { t } = useI18n();
  const { open } = useShell();
  const topbarHost = useAppTopbarHost();
  const { terminalNative, terminalSandbox } = useOsMode();
  const prefix = useId();
  const root = useRef<HTMLElement>(null);
  const preferences = useTerminalPreferences();
  const counter = useRef(2);
  const buttons = useRef(new Map<number, HTMLButtonElement>());
  const [tabs, setTabs] = useState<readonly Tab[]>([{ id: 1, profile: "sandbox", kind: null }]);
  const [active, setActive] = useState(1);

  useEffect(() => {
    // Minimal appliance images ship the native shell but no sandbox image.
    // Open the native tab instead of an unusable sandbox tab when it is the
    // only available terminal backend.
    if (terminalSandbox || !terminalNative) return;
    setTabs(current => current.length === 1 && current[0]?.profile === "sandbox" && current[0].kind === null
      ? [{ ...current[0], profile: "native" }]
      : current);
  }, [terminalNative, terminalSandbox]);

  useEffect(() => {
    const element = root.current;
    if (!element) return;
    const surface = terminalSurface(preferences);
    element.style.setProperty("--terminal-surface", surface.surface);
    element.style.setProperty("--terminal-glow", surface.glow);
    element.style.setProperty("--terminal-foreground", preferences.foreground);
    element.style.setProperty("--terminal-accent", preferences.accent);
    element.style.setProperty("--terminal-blur", `${preferences.glass ? preferences.blur : 0}px`);
    element.dataset.glass = preferences.glass ? "true" : "false";
  }, [preferences]);

  function preferredProfile(): Session["kind"] {
    return terminalNative && !terminalSandbox ? "native" : "sandbox";
  }
  function add(profile: Session["kind"] = preferredProfile()) {
    if (tabs.length >= MAX_TABS || (profile === "native" && !terminalNative)) return;
    const id = counter.current++;
    setTabs([...tabs, { id, profile, kind: null }]);
    setActive(id);
  }
  function close(id: number) {
    const index = tabs.findIndex(tab => tab.id === id);
    if (tabs.length === 1) {
      const replacement = counter.current++;
      setTabs([{ id: replacement, profile: preferredProfile(), kind: null }]);
      setActive(replacement);
      return;
    }
    const next = tabs.filter(tab => tab.id !== id);
    setTabs(next);
    if (id === active) {
      const replacement = next[Math.min(index, next.length - 1)]!;
      setActive(replacement.id);
      buttons.current.get(replacement.id)?.focus();
    }
  }

  const bar = <div className="os-terminal__bar">
      <div className="os-terminal__tabs" role="tablist" aria-label={t("terminal.tabs")}>
        {tabs.map((tab, index) => <div key={tab.id} className="os-terminal__tab" data-active={tab.id === active || undefined} role="presentation">
          <button type="button" role="tab" id={`${prefix}-tab-${tab.id}`}
            ref={element => { if (element) buttons.current.set(tab.id, element); else buttons.current.delete(tab.id); }}
            tabIndex={active === tab.id ? 0 : -1} aria-selected={active === tab.id}
            aria-controls={`${prefix}-panel-${tab.id}`} onClick={() => setActive(tab.id)}
            onKeyDown={event => {
              const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1
                : event.key === "ArrowRight" ? (index + 1) % tabs.length
                : event.key === "ArrowLeft" ? (index - 1 + tabs.length) % tabs.length : null;
              if (next === null) return;
              event.preventDefault();
              const id = tabs[next]!.id;
              setActive(id);
              buttons.current.get(id)?.focus();
            }}>
            {tab.profile === "native" ? <ShieldIcon aria-hidden="true" /> : <TerminalIcon aria-hidden="true" />}
            <span>{t((tab.kind ?? tab.profile) === "native" ? "terminal.native" : "terminal.bash")}</span>
          </button>
          <IconButton size="xs" variant="ghost" label={t("terminal.closeTab")} onClick={() => close(tab.id)}><WindowCloseIcon /></IconButton>
        </div>)}
      </div>
      <div className="os-terminal__tools">
        <IconButton size="sm" variant="ghost" label={t("terminal.newTab")} title={t("terminal.start")} disabled={tabs.length >= MAX_TABS} onClick={() => add()}>+</IconButton>
        {terminalNative ? <IconButton size="sm" variant="ghost" label={t("terminal.native")} title={t("terminal.native")}
          disabled={tabs.length >= MAX_TABS} onClick={() => add("native")}><ShieldIcon /></IconButton> : null}
        <IconButton size="sm" variant="ghost" label={t("terminal.appSettings")} onClick={() => open("/settings/apps/system/terminal")}><SettingsIcon /></IconButton>
      </div>
    </div>;

  return <section ref={root} className="os-terminal" aria-label={t("terminal.title")} data-glass={preferences.glass ? "true" : "false"}
    onKeyDown={event => {
      if (!(event.ctrlKey || event.metaKey) || !event.shiftKey || event.altKey) return;
      if (event.key.toLowerCase() === "t") { event.preventDefault(); event.stopPropagation(); add(); }
      if (event.key.toLowerCase() === "w") { event.preventDefault(); event.stopPropagation(); close(active); }
    }}>
    {topbarHost ? createPortal(bar, topbarHost) : bar}
    {tabs.map(tab => <div className="os-terminal__panel" role="tabpanel" key={tab.id} hidden={tab.id !== active}
      id={`${prefix}-panel-${tab.id}`} aria-labelledby={`${prefix}-tab-${tab.id}`}>
      <TerminalConsole profile={tab.profile} active={tab.id === active} onKind={kind => setTabs(current => current.map(item => item.id === tab.id ? { ...item, kind } : item))} />
    </div>)}
  </section>;
}

function TerminalConsole({ active, profile, onKind }: { active: boolean; profile: Session["kind"]; onKind: (kind: Tab["kind"]) => void }) {
  const { terminalNative, terminalSandbox } = useOsMode();
  const { t } = useI18n();
  const [session, setSession] = useState<Session | null>(null);
  const [status, setStatus] = useState<"connecting" | "running" | "closed" | "unavailable" | "denied">("closed");
  const host = useRef<HTMLDivElement>(null);
  const preferences = useTerminalPreferences();
  const [glassHost, setGlassHost] = useState<HTMLDivElement | null>(null);
  const glassMaterial = terminalGlassMaterial(preferences);
  useGlassElementHost(
    glassHost,
    glassMaterial,
    preferences.glass && active,
    preferences.glassBackend === "os" ? undefined : preferences.glassBackend,
  );
  const currentPreferences = useRef(preferences);
  currentPreferences.current = preferences;
  const emulator = useRef<Terminal | null>(null);
  const refit = useRef<() => void>(() => {});
  const visible = useRef(active);
  visible.current = active;
  const contextMenu = useContextMenu();
  const contextSelection = useRef("");
  const [hasSelection, setHasSelection] = useState(false);
  const [contextHasSelection, setContextHasSelection] = useState(false);

  async function copySelectionText(text = emulator.current?.getSelection() ?? "") {
    if (!text) return;
    await writeClipboardText(text);
    emulator.current?.focus();
  }

  async function pasteFromClipboard() {
    const terminal = emulator.current;
    if (!terminal) return;
    const text = await readClipboardText();
    if (text !== null && text.length > 0) {
      terminal.paste(text);
      terminal.focus();
      return;
    }
    terminal.focus();
    try { document.execCommand("paste"); } catch { /* clipboard permission unavailable */ }
  }

  function applyPreferences(terminal: Terminal, settings: TerminalPreferences) {
    terminal.options.fontSize = settings.fontSize;
    terminal.options.cursorBlink = settings.cursorBlink;
    terminal.options.cursorStyle = "block";
    terminal.options.cursorInactiveStyle = "block";
    terminal.options.scrollback = settings.scrollback;
    terminal.options.theme = terminalXtermTheme(settings);
  }
  useEffect(() => {
    if (emulator.current) applyPreferences(emulator.current, preferences);
    if (active) {
      refit.current();
      const frame = window.requestAnimationFrame(() => emulator.current?.focus());
      return () => window.cancelAnimationFrame(frame);
    }
  }, [preferences, active]);
  const autoStarted = useRef(false);
  useEffect(() => {
    if (profile !== "sandbox" || !terminalSandbox || autoStarted.current) return;
    autoStarted.current = true;
    setSession({ kind: "sandbox" });
    setStatus("connecting");
  }, [profile, terminalSandbox]);
  // Native tabs use the already authenticated rumahl OS session: no second
  // password prompt and no re-authentication when opening or reconnecting.
  useEffect(() => {
    if (profile !== "native" || !terminalNative || session) return;
    setSession({ kind: "native" });
    setStatus("connecting");
  }, [profile, terminalNative, session]);
  const sessionAllowed = session?.kind !== "native" || terminalNative;

  useEffect(() => {
    if (!sessionAllowed) {
      setSession(null);
      setStatus("closed");
    }
  }, [sessionAllowed]);

  useEffect(() => {
    if (!session || !sessionAllowed) return;
    let disposed = false;
    let cleanup = () => {};
    let releaseStyles: (() => void) | null = null;
    void Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit"), import("@xterm/xterm/css/xterm.css")])
      .then(([{ Terminal }, { FitAddon }]) => {
        if (disposed || !host.current) return;
        releaseStyles = keepXtermStylesNonce();
        const initial = currentPreferences.current;
        const terminal = new Terminal({
          fontSize: initial.fontSize,
          cursorBlink: initial.cursorBlink,
          scrollback: initial.scrollback,
          allowTransparency: true,
          fontFamily: "ui-monospace, monospace",
          cursorStyle: "block",
          cursorInactiveStyle: "block",
          drawBoldTextInBrightColors: true,
          theme: terminalXtermTheme(initial),
        });
        const fit = new FitAddon();
        terminal.loadAddon(fit);
        terminal.open(host.current);
        emulator.current = terminal;
        const url = new URL("/api/v1/shell/terminal/session", location.href);
        url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
        url.search = new URLSearchParams({ device: browserProfile().id, kind: session.kind }).toString();
        const socket = new WebSocket(url);
        socket.binaryType = "arraybuffer";
        const sendInput = (data: string) => {
          if (socket.readyState !== WebSocket.OPEN) return;
          const bytes = new TextEncoder().encode(data);
          // Keep every WebSocket frame below the server's 64 KiB limit, also
          // for large pasted blocks.
          for (let offset = 0; offset < bytes.length; offset += 8192) {
            socket.send(bytes.slice(offset, offset + 8192));
          }
        };
        const selectionListener = terminal.onSelectionChange(() => {
          if (visible.current) setHasSelection(terminal.hasSelection());
        });
        // Keyboard shortcuts must work before the shell sees them:
        // Ctrl/Cmd+C copies a selection (plain Ctrl+C without a selection stays
        // SIGINT), Ctrl/Cmd+V pastes, Ctrl+Shift+C/V and Insert variants work
        // as usual, and Tab is kept inside the terminal instead of moving
        // browser focus.
        terminal.attachCustomKeyEventHandler(event => {
          if (event.type !== "keydown") return true;
          const key = event.code || event.key;
          const ctrlShift = event.ctrlKey && event.shiftKey;
          if ((ctrlShift && key === "KeyC") || (event.metaKey && key === "KeyC") || (event.ctrlKey && key === "Insert")) {
            event.preventDefault();
            event.stopPropagation();
            void copySelectionText();
            return false;
          }
          if (event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey && key === "KeyC" && terminal.hasSelection()) {
            event.preventDefault();
            event.stopPropagation();
            void copySelectionText();
            return false;
          }
          if ((ctrlShift && key === "KeyV") || (event.metaKey && key === "KeyV") || (event.shiftKey && key === "Insert")) {
            event.preventDefault();
            event.stopPropagation();
            void pasteFromClipboard();
            return false;
          }
          if (event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey && key === "KeyV") {
            // Returning false lets the browser dispatch the native paste event
            // to the focused xterm textarea (including clipboard permissions).
            return false;
          }
          if (event.key === "Tab") {
            event.preventDefault();
            return true;
          }
          return true;
        });
        const resize = () => {
          if (!host.current?.clientWidth || !host.current.clientHeight) return;
          fit.fit();
          if (socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ rows: terminal.rows, cols: terminal.cols }));
        };
        refit.current = resize;
        socket.onopen = () => {
          resize();
          if (visible.current) terminal.focus();
        };
        socket.onmessage = event => {
          if (event.data instanceof ArrayBuffer) {
            setStatus("running");
            terminal.write(new Uint8Array(event.data));
          } else if (event.data === "denied" || event.data === "unavailable") setStatus(event.data);
        };
        socket.onerror = () => { if (!disposed) setStatus("unavailable"); };
        socket.onclose = () => {
          if (!disposed) setStatus(current => current === "denied" || current === "unavailable" ? current : "closed");
        };
        const keyboard = terminal.onData(sendInput);
        const observer = new ResizeObserver(resize);
        observer.observe(host.current);
        cleanup = () => {
          emulator.current = null;
          refit.current = () => {};
          observer.disconnect();
          keyboard.dispose();
          selectionListener.dispose();
          socket.close();
          terminal.dispose();
          releaseStyles?.();
          releaseStyles = null;
        };
      })
      .catch(() => {
        releaseStyles?.();
        releaseStyles = null;
        if (!disposed) setStatus("unavailable");
      });
    return () => {
      disposed = true;
      cleanup();
      releaseStyles?.();
      releaseStyles = null;
    };
  }, [session, sessionAllowed]);

  function start(next: Session) {
    setStatus("connecting");
    setSession(next);
    onKind(next.kind);
  }

  const contextItems: ContextMenuEntry[] = [
    { id: "copy", label: t("context.copy"), icon: <CopyIcon />, shortcut: t("terminal.shortcut.copy"), disabled: !contextHasSelection && !hasSelection, onSelect: () => void copySelectionText(contextSelection.current || undefined) },
    { id: "paste", label: t("context.paste"), icon: <PasteIcon />, shortcut: t("terminal.shortcut.paste"), onSelect: () => void pasteFromClipboard() },
    "separator",
    { id: "select-all", label: t("context.selectAll"), icon: <SelectAllIcon />, shortcut: t("context.shortcut.selectAll"), onSelect: () => { emulator.current?.selectAll(); emulator.current?.focus(); } },
    { id: "clear", label: t("terminal.clear"), icon: <ClearIcon />, onSelect: () => { emulator.current?.clear(); emulator.current?.focus(); } }
  ];

  return <section className="os-terminal__console" aria-label={t("terminal.title")}>
    <div className="os-terminal__screen"
      onPointerDown={() => emulator.current?.focus()}
      onMouseDownCapture={(event) => {
        if (event.button !== 2 || !emulator.current) return;
        contextSelection.current = emulator.current.getSelection() ?? "";
        setContextHasSelection(Boolean(contextSelection.current));
      }}
      onContextMenu={(event) => {
        if (!emulator.current) return;
        event.preventDefault();
        event.stopPropagation();
        contextSelection.current = emulator.current.getSelection() ?? "";
        setContextHasSelection(Boolean(contextSelection.current));
        contextMenu.onContextMenu(event);
      }}>
      {preferences.glass ? <div ref={setGlassHost} className="os-terminal__glass" aria-hidden="true" /> : null}
      {session ? <div className="os-terminal__emulator" ref={host} aria-label={t("terminal.output")} /> : null}
      {!session ? <div className={`os-terminal__start${profile === "native" ? " os-terminal__start--native" : ""}`}>
        {profile !== "native" ? <div className="os-terminal__start-card">
          <span className="os-terminal__start-icon" aria-hidden="true"><TerminalIcon /></span>
          <p>{t(terminalSandbox ? "terminal.startHelp" : "terminal.sandboxUnavailable")}</p>
          <Button size="sm" disabled={!terminalSandbox} onClick={() => start({ kind: "sandbox" })}>{t("terminal.start")}</Button>
        </div> : null}
        {profile === "native" ? <div className="os-terminal__native-card">
          <span className="os-terminal__native-icon" aria-hidden="true"><ShieldIcon /></span>
          <div className="os-terminal__native-copy">
            <h2>{t("terminal.native")}</h2>
            <p>{terminalNative ? t("terminal.nativeHelp") : t("terminal.status.denied")}</p>
          </div>
        </div> : null}
      </div> : null}
      {session && (status === "denied" || status === "unavailable") ?
        <p className="os-terminal__error" role="alert">{t(`terminal.status.${status}`)}</p> : null}
    </div>
    <ContextMenu open={contextMenu.open} x={contextMenu.x} y={contextMenu.y} onClose={contextMenu.close}
      items={contextItems} label={t("terminal.contextMenu")} />
  </section>;
}
