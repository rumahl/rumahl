import { useEffect, useState } from "react";
import { SettingsIcon } from "../icons";
import filesAppIcon from "./files/folder-icons/folder-app.svg";
import petsAppIcon from "./pets/pet-icon.svg";
import defaultAppIcon from "./default-icons/default-app.svg";
import editorAppIcon from "./builtin-icons/editor.svg";
import storeAppIcon from "./builtin-icons/store.svg";
import settingsAppIcon from "./builtin-icons/settings.svg";
import { useI18n } from "../i18n";
import { ShellLink } from "../routing/ShellLink";
import { rememberRecent } from "./recents";
import type { ShellApp } from "./useShellApps";

function iconCoverage(image: HTMLImageElement): number {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = 32;
    canvas.height = 32;
    const context = canvas.getContext("2d", {willReadFrequently: true});
    if (!context) return 1;
    context.drawImage(image, 0, 0, 32, 32);
    const {data} = context.getImageData(0, 0, 32, 32);
    let opaque = 0;
    for (let index = 3; index < data.length; index += 4) {
      if ((data[index] ?? 0) > 220) opaque += 1;
    }
    return opaque / (32 * 32);
  } catch {
    return 1;
  }
}

export function AppIcon({ app }: { app: ShellApp }) {
  const [failed, setFailed] = useState(false);
  const [fit, setFit] = useState<"cover" | "contain">("cover");
  useEffect(() => { setFailed(false); setFit("cover"); }, [app.icon]);
  const attach = (image: HTMLImageElement | null) => {
    if (!image || !image.complete || !image.naturalWidth) return;
    const ratio = image.naturalWidth / image.naturalHeight;
    const square = Number.isFinite(ratio) && Math.abs(ratio - 1) <= 0.03;
    setFit(square && iconCoverage(image) >= 0.82 ? "cover" : "contain");
  };
  if (app.icon && !failed) return <img
    ref={attach}
    className="icon"
    src={app.icon}
    alt=""
    data-fit={fit}
    onLoad={(event) => {
      const image = event.currentTarget;
      const ratio = image.naturalWidth / image.naturalHeight;
      const square = Number.isFinite(ratio) && Math.abs(ratio - 1) <= 0.03;
      setFit(square && iconCoverage(image) >= 0.82 ? "cover" : "contain");
    }}
    onError={() => setFailed(true)}
  />;
  if (app.id === "files") return <span className="app-icon-folder" aria-hidden="true"><img className="app-icon-folder__art" src={filesAppIcon} alt="" draggable={false} /></span>;
  if (app.id === "pets") return <img className="app-icon-pets" src={petsAppIcon} alt="" draggable={false} />;
  if (app.id === "editor") return <img className="app-icon-default" src={editorAppIcon} alt="" draggable={false} />;
  if (app.id === "store") return <img className="app-icon-default" src={storeAppIcon} alt="" draggable={false} />;
  if (app.id === "settings") return <img className="app-icon-default" src={settingsAppIcon} alt="" draggable={false} />;
  return <img className="app-icon-default" src={defaultAppIcon} alt="" draggable={false} />;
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
  if (app.pending) {
    // iOS-style pending install: dimmed icon, progress ring around it and the
    // percentage instead of a launch affordance.
    const percent = Math.max(3, Math.min(100, Math.round(app.pending.percent)));
    const label = app.pending.phase === "needs-consent" ? t("store.installNeedsConsent") : `${percent}%`;
    return <div className="app-tile-item">
      <div className="app-tile" data-pending="true" role="status" aria-label={`${app.title} · ${label}`}>
        <span className="app-tile__icon" aria-hidden="true">
          <AppIcon app={app} />
          <span
            className="app-tile__progress"
            ref={(node) => { node?.style.setProperty("--pending-progress", `${percent}%`); }}
          />
        </span>
        <span>{app.title}</span>
        <small>{label}</small>
      </div>
    </div>;
  }
  return <div className="app-tile-item">
    <ShellLink className="app-tile" data-app-id={app.id} to={app.path} onClick={() => { rememberRecent(app.path); onNavigate?.(app.path); }}>
      <span className={`app-tile__icon${app.system ? " is-system" : ""}`} aria-hidden="true">
        <AppIcon app={app} />
        {status ? <i className={`app-tile__status app-tile__status--${status}`} /> : null}
      </span>
      <span>{app.title}</span>{!minimal && !app.launchable ? <small>{app.revoked ? t("apps.revoked") : app.runtime === "native" ? t("apps.headlessRuntime") : t("apps.notLaunchable")}</small> : null}
    </ShellLink>
    {!minimal && settingsTarget ? <ShellLink className="app-tile__settings" to={settingsTarget} aria-label={t("appSettings.open")} onClick={() => onNavigate?.(settingsTarget)}><SettingsIcon /></ShellLink> : null}
  </div>;
}
