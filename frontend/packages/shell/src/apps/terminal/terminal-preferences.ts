import { useSyncExternalStore } from "react";
import { GLASS_MATERIALS, type GlassMaterial } from "@rumahl/ui/glass";

const key = "rumahl.terminal.appearance";

export type TerminalThemeId = "midnight" | "graphite" | "ocean" | "forest" | "amber" | "light" | "custom";
export type TerminalGlassBackend = "os" | "webgl" | "svg" | "css";

export interface TerminalThemePreset {
  id: Exclude<TerminalThemeId, "custom">;
  background: string;
  foreground: string;
  accent: string;
}

export const terminalThemePresets: readonly TerminalThemePreset[] = [
  { id: "midnight", background: "#15191e", foreground: "#edf1f5", accent: "#d7ffe7" },
  { id: "graphite", background: "#1b1d21", foreground: "#e8ebef", accent: "#c7d2fe" },
  { id: "ocean", background: "#0c1b26", foreground: "#e3f4fb", accent: "#8be9fd" },
  { id: "forest", background: "#111d17", foreground: "#e7f5ec", accent: "#b7f7c8" },
  { id: "amber", background: "#201811", foreground: "#f7ead8", accent: "#ffd796" },
  { id: "light", background: "#f6f7f4", foreground: "#1b221d", accent: "#1f6b4a" },
];

export interface TerminalPreferences {
  fontSize: number;
  cursorBlink: boolean;
  scrollback: number;
  theme: TerminalThemeId;
  background: string;
  foreground: string;
  accent: string;
  backgroundGlow: boolean;
  glass: boolean;
  glassBackend: TerminalGlassBackend;
  opacity: number;
  blur: number;
}

export const terminalDefaultPreferences: TerminalPreferences = {
  fontSize: 14,
  cursorBlink: true,
  scrollback: 3000,
  theme: "midnight",
  background: "#15191e",
  foreground: "#edf1f5",
  accent: "#d7ffe7",
  backgroundGlow: true,
  glass: false,
  glassBackend: "os",
  opacity: 0.72,
  blur: 18,
};

const HEX = /^#[0-9a-fA-F]{6}$/;
const listeners = new Set<() => void>();

function hex(value: unknown, fallback: string) {
  return typeof value === "string" && HEX.test(value) ? value.toLowerCase() : fallback;
}

function numberInRange(value: unknown, minimum: number, maximum: number, fallback: number, integer = false) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  const clamped = Math.min(maximum, Math.max(minimum, value));
  return integer ? Math.round(clamped) : Math.round(clamped * 100) / 100;
}

function normalizeTheme(value: unknown): TerminalThemeId {
  if (terminalThemePresets.some(preset => preset.id === value)) return value as TerminalThemeId;
  return value === "custom" ? "custom" : terminalDefaultPreferences.theme;
}

function normalizeGlassBackend(value: unknown): TerminalGlassBackend {
  return value === "os" || value === "webgl" || value === "svg" || value === "css"
    ? value : terminalDefaultPreferences.glassBackend;
}

function read(): TerminalPreferences {
  try {
    const saved = JSON.parse(localStorage.getItem(key) ?? "{}") as Partial<TerminalPreferences>;
    const theme = normalizeTheme(saved.theme);
    const preset = terminalThemePresets.find(item => item.id === theme) ?? terminalThemePresets[0]!;
    return {
      fontSize: Number.isInteger(saved.fontSize) && saved.fontSize! >= 10 && saved.fontSize! <= 24 ? saved.fontSize! : terminalDefaultPreferences.fontSize,
      cursorBlink: typeof saved.cursorBlink === "boolean" ? saved.cursorBlink : terminalDefaultPreferences.cursorBlink,
      scrollback: saved.scrollback === 1000 || saved.scrollback === 3000 || saved.scrollback === 10000
        ? saved.scrollback : terminalDefaultPreferences.scrollback,
      theme,
      background: hex(saved.background, preset.background),
      foreground: hex(saved.foreground, preset.foreground),
      accent: hex(saved.accent, preset.accent),
      backgroundGlow: typeof saved.backgroundGlow === "boolean" ? saved.backgroundGlow : terminalDefaultPreferences.backgroundGlow,
      glass: typeof saved.glass === "boolean" ? saved.glass : terminalDefaultPreferences.glass,
      glassBackend: normalizeGlassBackend(saved.glassBackend),
      opacity: numberInRange(saved.opacity, 0.25, 1, terminalDefaultPreferences.opacity),
      blur: numberInRange(saved.blur, 0, 40, terminalDefaultPreferences.blur, true),
    };
  } catch { return terminalDefaultPreferences; }
}

let preferences = typeof window === "undefined" ? terminalDefaultPreferences : read();

function broadcast() { for (const listener of listeners) listener(); }
function onStorage(event: StorageEvent) {
  if (event.key !== key && event.key !== null) return;
  preferences = read();
  broadcast();
}
function subscribe(listener: () => void) {
  if (!listeners.size) window.addEventListener("storage", onStorage);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (!listeners.size) window.removeEventListener("storage", onStorage);
  };
}
export function useTerminalPreferences() {
  return useSyncExternalStore(subscribe, () => preferences, () => terminalDefaultPreferences);
}
export function saveTerminalPreferences(patch: Partial<TerminalPreferences>) {
  preferences = { ...preferences, ...patch };
  try { localStorage.setItem(key, JSON.stringify(preferences)); } catch { /* Continue with the in-memory preference. */ }
  broadcast();
}

function rgb(hexColor: string) {
  const value = hexColor.replace("#", "");
  return {
    r: parseInt(value.slice(0, 2), 16),
    g: parseInt(value.slice(2, 4), 16),
    b: parseInt(value.slice(4, 6), 16),
  };
}

export function rgba(hexColor: string, alpha: number) {
  const { r, g, b } = rgb(hexColor);
  return `rgba(${r}, ${g}, ${b}, ${Math.max(0, Math.min(1, alpha))})`;
}

export function isLightTerminal(settings: TerminalPreferences) {
  const { r, g, b } = rgb(settings.background);
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255 > 0.58;
}

const DARK_PALETTE = {
  black: "#15191e",
  red: "#e06c75",
  green: "#98c379",
  yellow: "#e5c07b",
  blue: "#61afef",
  magenta: "#c678dd",
  cyan: "#56b6c2",
  white: "#d7dae0",
  brightBlack: "#5c6370",
  brightRed: "#ff7b86",
  brightGreen: "#b5e890",
  brightYellow: "#ffd68a",
  brightBlue: "#82c2ff",
  brightMagenta: "#e29aff",
  brightCyan: "#7fe0eb",
  brightWhite: "#ffffff",
};

const LIGHT_PALETTE = {
  black: "#1b221d",
  red: "#b42832",
  green: "#267a47",
  yellow: "#8a5a00",
  blue: "#1f5fa8",
  magenta: "#8237a0",
  cyan: "#1a7a84",
  white: "#5a655d",
  brightBlack: "#6b756d",
  brightRed: "#d23a44",
  brightGreen: "#2f9557",
  brightYellow: "#a86e00",
  brightBlue: "#2d76c9",
  brightMagenta: "#9c4abd",
  brightCyan: "#2396a2",
  brightWhite: "#1b221d",
};

export function terminalXtermTheme(settings: TerminalPreferences) {
  const light = isLightTerminal(settings);
  return {
    background: settings.glass ? "rgba(0, 0, 0, 0)" : settings.background,
    foreground: settings.foreground,
    cursor: settings.accent,
    cursorAccent: settings.background,
    selectionBackground: light ? "#b8d4c5" : "#475c62",
    ...(light ? LIGHT_PALETTE : DARK_PALETTE),
  };
}

export function terminalSurface(settings: TerminalPreferences) {
  return {
    surface: rgba(settings.background, settings.glass ? settings.opacity : 1),
    glow: settings.backgroundGlow
      ? rgba(settings.accent, settings.glass ? Math.min(0.34, settings.opacity * 0.38) : 0.12)
      : "transparent",
  };
}

/**
 * The terminal glass uses the same rumahl UI Iris glass contract as the dock
 * and widgets, so the shared glass engine can render it with WebGL refraction,
 * SVG backdrop refraction or CSS blur.
 */
export function terminalGlassMaterial(settings: TerminalPreferences): GlassMaterial {
  return {
    ...GLASS_MATERIALS.widget,
    radius: 12,
    bevel: 18,
    refraction: 32,
    chroma: 0.22,
    blur: Math.max(0.25, settings.blur / 4),
    tint: rgba(settings.background, settings.opacity),
  };
}
