import { useEffect, useState } from "react";
import { SettingsIcon, WindowStackIcon } from "../icons";
import { AppIconImage } from "./AppIconImage";
import filesAppIcon from "./files/folder-icons/folder-app.svg";
import petsAppIcon from "./pets/pet-icon.svg";
import settingsAppIcon from "./settings/settings-icon.svg";
import terminalAppIcon from "./terminal/terminal-icon.svg";
import storeAppIcon from "./store/store-icon.svg";
import editorAppIcon from "./editor/editor-icon.svg";
import activityManagerAppIcon from "./activity-manager/activity-manager-icon.svg";
import activityAppIcon from "./activity/activity-icon.svg";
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
import { badgeForApp, badgeLabel, useAppBadges } from "../app-badges";
import { TruncatedName } from "../components/TruncatedName";
import { operationStatusLabel } from "./client";
import { storeAppIconSrc, useAppInstallCompletion, useStoreAppIcons } from "./AppCatalog";

export function AppIcon({ app }: { app: Pick<ShellApp, "id" | "title" | "icon" | "system"> }) {
  const storeIcons = useStoreAppIcons();
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  useEffect(() => {
    // Artwork requests may fail while the device is still booting or
    // reconnecting; retry them once the shell comes back instead of leaving a
    // permanent initial-letter placeholder.
    const clear = () => setFailedSrc(null);
    window.addEventListener("online", clear);
    window.addEventListener("rumahl:live-connected", clear);
    return () => {
      window.removeEventListener("online", clear);
      window.removeEventListener("rumahl:live-connected", clear);
    };
  }, []);
  if (app.icon && app.icon !== failedSrc) {
    return <AppIconImage key={app.icon} className="icon" src={app.icon} onError={() => setFailedSrc(app.icon!)} />;
  }
  // Vendor runtime icons are shipped with the shell: they are the same for
  // every installation and must not depend on a store-provided icon URL.
  if (app.id === "com.rumahl.streaming") return <span className="app-icon-stream" aria-hidden="true"><WindowStackIcon /></span>;
  if (app.id === "com.rumahl.linux-runtime") return <AppIconImage className="app-icon-vendor" src={linuxRuntimeIcon} />;
  if (app.id === "com.google.chrome") return <AppIconImage className="app-icon-vendor" src={chromeIcon} />;
  if (app.id === "com.microsoft.edge") return <AppIconImage className="app-icon-vendor" src={edgeIcon} />;
  if (app.id === "com.brave.browser") return <AppIconImage className="app-icon-vendor" src={braveIcon} />;
  if (app.id === "org.chromium.chromium") return <AppIconImage className="app-icon-vendor" src={chromiumIcon} />;
  if (app.id === "com.rumahl.streamdemo" || app.id === "com.rumahl.streamdemo-default") return <AppIconImage className="app-icon-vendor" src={streamDemoIcon} />;
  if (app.system) {
    if (app.id === "files") return <span className="app-icon-folder" aria-hidden="true"><AppIconImage className="app-icon-folder__art" src={filesAppIcon} /></span>;
    if (app.id === "pets") return <AppIconImage className="icon app-icon-pets" src={petsAppIcon} />;
    if (app.id === "terminal") return <AppIconImage className="icon app-icon-terminal" src={terminalAppIcon} />;
    if (app.id === "settings") return <AppIconImage className="icon app-icon-settings" src={settingsAppIcon} />;
    if (app.id === "store") return <AppIconImage className="icon app-icon-store" src={storeAppIcon} />;
    if (app.id === "editor") return <AppIconImage className="icon app-icon-editor" src={editorAppIcon} />;
    if (app.id === "tasks") return <AppIconImage className="icon app-icon-activity" src={activityManagerAppIcon} />;
    if (app.id === "activity") return <AppIconImage className="icon app-icon-activitys" src={activityAppIcon} />;
  }
  // Every surface (updates, activity, app lists, ...) gets the real Store
  // artwork even when the caller only knows the app id/title. The persistent
  // cache is hydrated by AppCatalog from the device and the configured stores.
  const cachedIcon = storeAppIconSrc(storeIcons, app.id);
  if (cachedIcon && cachedIcon !== failedSrc) {
    return <AppIconImage key={cachedIcon} className="icon" src={cachedIcon} onError={() => setFailedSrc(cachedIcon)} />;
  }
  const [initial] = Array.from(app.title.trim() || app.id);
  return <span className="app-icon-glyph app-icon-initial" data-glyph="initial" aria-hidden="true">{initial?.toUpperCase()}</span>;
}

export function AppInstallProgress({ stage, action = "install", detail }: {
  stage?: string | undefined;
  action?: string | undefined;
  detail?: string | undefined;
}) {
  const { t } = useI18n();
  const status = operationStatusLabel(t, stage ?? "install", action);
  const radius = 24;
  return <span className="app-install-progress" role="progressbar" aria-label={status} aria-valuetext={detail ? `${status} · ${detail}` : status} title={status}>
    <svg viewBox="0 0 56 56" aria-hidden="true">
      <circle className="app-install-progress__track" cx="28" cy="28" r={radius} />
      <circle className="app-install-progress__value" cx="28" cy="28" r={radius}
        strokeDasharray="35 116" />
    </svg>
  </span>;
}

export function AppInstallCompleteBadge() {
  return <span className="app-install-complete" aria-hidden="true">
    <span>
      <svg viewBox="0 0 24 24">
        <path d="M5.5 12.5l4.2 4.2L18.6 7.8" />
      </svg>
    </span>
  </span>;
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
  const badges = useAppBadges();
  const badge = badgeForApp(badges, app.id);
  const settingsTarget = app.managePath ?? app.settingsPath;
  const installing = app.installing === true;
  const justCompleted = useAppInstallCompletion(app.id);
  return <div className="app-tile-item">
    <ShellLink className={`app-tile${installing ? " is-installing" : ""}${justCompleted && !installing ? " is-install-complete" : ""}`} data-app-id={app.id} to={app.path} aria-disabled={!app.launchable || installing || undefined}
      onClick={event => {
        if (!app.launchable || installing) { event.preventDefault(); return; }
        rememberRecent(app.path);
        onNavigate?.(app.path);
      }}>
      <span className={`app-tile__icon${app.system ? " is-system" : ""}${installing ? " is-installing" : ""}${justCompleted && !installing ? " is-install-complete" : ""}`} aria-hidden={installing ? undefined : "true"}>
        <AppIcon app={app} />
        {installing ? <AppInstallProgress stage={app.installStage} action={app.installAction} detail={app.installDetail} /> : null}
        {justCompleted && !installing ? <AppInstallCompleteBadge /> : null}
        {!installing && status ? <i className={`app-tile__status app-tile__status--${status}`} /> : null}
        {!installing && badge > 0 ? <span className="app-tile__badge" aria-hidden="true">{badgeLabel(badge)}</span> : null}
      </span>
      {installing
        ? <span className="app-tile__title app-tile__title--installing" role="status">
            <TruncatedName className="app-tile__install-name" text={app.title} />
            <span className="app-tile__install-status">{operationStatusLabel(t, app.installStage ?? "queued", app.installAction)}</span>
          </span>
        : <TruncatedName className="app-tile__title" text={app.title} />}
      {!minimal && !app.launchable && !installing ? <small>{t("apps.notLaunchable")}</small> : null}
    </ShellLink>
    {!minimal && settingsTarget && !installing ? <ShellLink className="app-tile__settings" to={settingsTarget} aria-label={t("appSettings.open")} onClick={() => onNavigate?.(settingsTarget)}><SettingsIcon /></ShellLink> : null}
  </div>;
}
