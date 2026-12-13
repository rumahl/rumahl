import { useEffect, useState } from "react";
import { SettingsIcon, StoreIcon, WindowStackIcon } from "../icons";
import filesAppIcon from "./files/folder-icons/folder-app.svg";
import petsAppIcon from "./pets/pet-icon.svg";
import chromeIcon from "../store/browsers/chrome.svg";
import edgeIcon from "../store/browsers/edge.svg";
import braveIcon from "../store/browsers/brave.png";
import chromiumIcon from "../store/browsers/chromium.svg";
import linuxRuntimeIcon from "../store/browsers/linux-runtime.svg";
import streamDemoIcon from "../store/browsers/stream-demo.svg";
import { useI18n } from "../i18n";
import { ShellLink } from "../routing/ShellLink";
import { rememberRecent } from "./recents";
import type { ShellApp } from "./useShellApps";

function DocumentIcon() {
  return <svg viewBox="0 0 40 40" aria-hidden="true">
    <path fill="white" d="M8 3h13l9 9v20a4 4 0 0 1-4 4H8a4 4 0 0 1-4-4V7a4 4 0 0 1 4-4Z" />
    <path fill="var(--glyph-dark)" opacity=".32" d="M21 3v6a3 3 0 0 0 3 3h6Z" />
    <path stroke="var(--glyph-dark)" strokeWidth="2.4" strokeLinecap="round" fill="none" d="M10 15h12M10 21h8M10 27h4" />
    <path fill="var(--glyph-dark)" stroke="white" strokeWidth="1.8" strokeLinejoin="round" d="m18 35 1.6-7.5L32 15a3 3 0 0 1 4 0l1.5 1.5a3 3 0 0 1 0 4L25 33Z" />
    <path stroke="white" strokeWidth="1.7" d="m30 17 5.5 5.5" />
  </svg>;
}

export function AppIcon({ app }: { app: ShellApp }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => { setFailed(false); }, [app.icon]);
  if (app.icon && !failed) return <img className="icon" src={app.icon} alt="" onError={() => setFailed(true)} />;
  // Vendor runtime icons are shipped with the shell: they are the same for
  // every installation and must not depend on a store-provided icon URL.
  if (app.id === "com.rumahl.streaming") return <span className="app-icon-stream" aria-hidden="true"><WindowStackIcon /></span>;
  if (app.id === "com.rumahl.linux-runtime") return <img className="app-icon-vendor" src={linuxRuntimeIcon} alt="" draggable={false} />;
  if (app.id === "com.google.chrome") return <img className="app-icon-vendor" src={chromeIcon} alt="" draggable={false} />;
  if (app.id === "com.microsoft.edge") return <img className="app-icon-vendor" src={edgeIcon} alt="" draggable={false} />;
  if (app.id === "com.brave.browser") return <img className="app-icon-vendor" src={braveIcon} alt="" draggable={false} />;
  if (app.id === "org.chromium.chromium") return <img className="app-icon-vendor" src={chromiumIcon} alt="" draggable={false} />;
  if (app.id === "com.rumahl.streamdemo" || app.id === "com.rumahl.streamdemo-default") return <img className="app-icon-vendor" src={streamDemoIcon} alt="" draggable={false} />;
  if (app.system) {
    if (app.id === "files") return <span className="app-icon-folder" aria-hidden="true"><img className="app-icon-folder__art" src={filesAppIcon} alt="" draggable={false} /></span>;
    if (app.id === "pets") return <img className="app-icon-pets" src={petsAppIcon} alt="" draggable={false} />;
    const Icon = app.id === "editor" ? DocumentIcon : app.id === "store" ? StoreIcon : app.id === "settings" ? SettingsIcon : null;
    if (Icon) return <span className="app-icon-glyph" data-glyph={app.id} aria-hidden="true"><Icon /></span>;
  }
  // Keep the colour stable across languages and title changes. Installed
  // apps never borrow a system glyph just by matching a built-in ID.
  let tone = 0;
  for (const char of app.id) tone = (tone * 31 + char.charCodeAt(0)) % 7;
  const [initial] = Array.from(app.title.trim() || app.id);
  return <span className="app-icon-glyph" data-glyph={tone} aria-hidden="true">{initial?.toUpperCase()}</span>;
}

export function AppTile({ app, onNavigate, minimal = false, status }: {
  app: ShellApp;
  onNavigate?: ((path: string) => void) | undefined;
  /** Launcher mode: no settings gear and no launchability caption. */
  minimal?: boolean;
  /** Optional live status dot shown in the icon's top-right corner. */
  status?: "running" | "stopped" | "unknown";
}) {
  const { t } = useI18n();
  const settingsTarget = app.managePath ?? app.settingsPath;
  return <div className="app-tile-item">
    <ShellLink className="app-tile" data-app-id={app.id} to={app.path} onClick={() => { rememberRecent(app.path); onNavigate?.(app.path); }}>
      <span className={`app-tile__icon${app.system ? " is-system" : ""}`} aria-hidden="true">
        <AppIcon app={app} />
        {status ? <i className={`app-tile__status app-tile__status--${status}`} /> : null}
      </span>
      <span>{app.title}</span>{!minimal && !app.launchable ? <small>{t("apps.notLaunchable")}</small> : null}
    </ShellLink>
    {!minimal && settingsTarget ? <ShellLink className="app-tile__settings" to={settingsTarget} aria-label={t("appSettings.open")} onClick={() => onNavigate?.(settingsTarget)}><SettingsIcon /></ShellLink> : null}
  </div>;
}
