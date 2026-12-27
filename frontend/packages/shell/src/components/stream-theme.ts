import type { BridgeTheme } from "@rumahl/contracts/bridge";

const STYLE_ID = "rumahl-stream-theme";
const CHROME_STYLE_ID = "rumahl-stream-chrome";

/** Keep the engine's canvas and input layer, remove its dashboard chrome. */
const CHROME_CSS = `
#root, #dashboard-root, #player-ui-root, #touch-gamepad-host,
[data-base-ui-portal], [data-slot="dialog-overlay"], [data-slot="dialog-content"] {
  display: none !important;
}
#app { position: fixed !important; inset: 0 !important; }
html, body { margin: 0 !important; overflow: hidden !important; background: var(--rumahl-background, #050807) !important; }
.video-container {
  position: fixed !important;
  inset: 0 !important;
  width: 100% !important;
  height: 100% !important;
  margin: 0 !important;
  padding: 0 !important;
  border-radius: 0 !important;
  background: var(--rumahl-background, #050807) !important;
}
/* Normal connection states are reported by the shell's own toast; the engine
   bar only surfaces failures it alone can see (decode errors, bad tokens). */
.video-container .status-bar {
  position: fixed !important;
  top: 12px !important;
  bottom: auto !important;
  left: 50% !important;
  z-index: 6 !important;
  width: max-content !important;
  max-width: min(560px, calc(100% - 24px)) !important;
  transform: translateX(-50%) !important;
  padding: 8px 14px !important;
  border: 1px solid var(--rumahl-border, color-mix(in srgb, var(--rumahl-text, #eef0ef) 18%, transparent)) !important;
  border-radius: 12px !important;
  background: color-mix(in srgb, var(--rumahl-surface, #151719) 94%, transparent) !important;
  color: var(--rumahl-text, #eef0ef) !important;
  box-shadow: inset 0 1px 0 #ffffff14, 0 12px 30px #0006 !important;
  backdrop-filter: blur(18px) saturate(1.2) !important;
  font: 500 12px/1.45 system-ui, sans-serif !important;
  text-align: center !important;
}
.video-container .status-bar.rumahl-status-quiet { display: none !important; }
/* The engine positions and scales its canvas itself. Forcing a width/height
   here desynchronises its pointer-coordinate transform, so clicks land off
   target inside the streamed app. */
.video-container #playButton {
  padding: 11px 16px !important;
  border: 1px solid var(--rumahl-border, color-mix(in srgb, var(--rumahl-text, #eef0ef) 18%, transparent)) !important;
  border-radius: 12px !important;
  color: var(--rumahl-text, #eef0ef) !important;
  background: color-mix(in srgb, var(--rumahl-surface, #151719) 88%, transparent) !important;
  box-shadow: inset 0 1px 0 #ffffff14, 0 12px 30px #0006 !important;
  backdrop-filter: blur(18px) saturate(1.2) !important;
  font: 600 13px/1.2 system-ui, sans-serif !important;
}
.video-container #playButton:hover {
  background: color-mix(in srgb, var(--rumahl-surface, #151719) 98%, transparent) !important;
}
`;

function themeCss(theme: BridgeTheme): string {
  const palette = theme.palette;
  return [
    `:root{color-scheme:${theme.scheme};`,
    `--rumahl-background:${palette.background};`,
    `--rumahl-surface:${palette.surface};`,
    `--rumahl-text:${palette.text};`,
    `--rumahl-text-muted:${palette.textMuted};`,
    `--rumahl-border:${palette.border};`,
    `--rumahl-accent:${palette.accent};`,
    `--rumahl-on-accent:${palette.onAccent}}`
  ].join("");
}

/**
 * Projects the OS theme into a same-origin streamed app and keeps it in sync.
 *
 * Standalone services (Nextcloud, Plesk, …) embedded by the shell as streams
 * opt in by reading `window.rumahlTheme`, the `--rumahl-*` CSS variables, the
 * `data-rumahl-theme` attribute or the `rumahl:theme` document event. Cross-origin
 * frames are ignored (the access is wrapped and a failure is a no-op).
 */
export function applyStreamTheme(iframe: HTMLIFrameElement | null, theme: BridgeTheme): void {
  if (!iframe) return;
  let doc: Document | null;
  try {
    doc = iframe.contentDocument;
  } catch {
    return;
  }
  const root = doc?.documentElement;
  if (!doc || !root) return;
  root.dataset.rumahlTheme = theme.scheme;
  root.style.setProperty("color-scheme", theme.scheme);
  let style = doc.getElementById(STYLE_ID) as HTMLStyleElement | null;
  if (!style) {
    style = doc.createElement("style");
    style.id = STYLE_ID;
    (doc.head ?? root).appendChild(style);
  }
  style.textContent = themeCss(theme);
  const view = doc.defaultView;
  if (view) {
    (view as unknown as { rumahlTheme?: BridgeTheme }).rumahlTheme = theme;
    try {
      doc.dispatchEvent(new view.CustomEvent("rumahl:theme", { detail: theme }));
    } catch {
      /* the document went away */
    }
  }
}

/** Engine status words the shell already reports in its own toast. */
const QUIET_STATUS = /^(?:connect(?:ing|ed)|reconnect(?:ing|ed)|connection established|initializing websocket mode|waiting for stream|disconnected|server closed|closed)\b/i;

const statusObservers = new WeakMap<Document, MutationObserver>();

/** Keep the engine's own bar for failures; hide the routine connection words. */
function watchEngineStatus(doc: Document): void {
  if (statusObservers.has(doc)) return;
  const sync = () => {
    const element = doc.getElementById("status-display");
    if (!element) return;
    const text = (element.textContent ?? "").trim();
    element.classList.toggle("rumahl-status-quiet", text === "" || QUIET_STATUS.test(text));
  };
  const observer = new MutationObserver(sync);
  observer.observe(doc.documentElement, { childList: true, subtree: true, characterData: true });
  statusObservers.set(doc, observer);
  sync();
}

/** Hide the stock Selkies dashboard and let the shell own the window chrome. */
export function applyStreamChrome(iframe: HTMLIFrameElement | null): void {
  if (!iframe) return;
  let doc: Document | null;
  try {
    doc = iframe.contentDocument;
  } catch {
    return;
  }
  const root = doc?.documentElement;
  if (!doc || !root) return;
  let style = doc.getElementById(CHROME_STYLE_ID) as HTMLStyleElement | null;
  if (!style) {
    style = doc.createElement("style");
    style.id = CHROME_STYLE_ID;
    (doc.head ?? root).appendChild(style);
  }
  style.textContent = CHROME_CSS;
  watchEngineStatus(doc);
}
