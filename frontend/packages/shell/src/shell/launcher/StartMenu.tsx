import { useEffect, useMemo, useRef, useState } from "react";
import { useRecents, resolveRecentApp } from "../../apps/recents";
import { AppIcon, AppTile } from "../../apps/AppTile";
import { PlayIcon, RefreshIcon, SearchIcon, StopIcon, WindowCloseIcon } from "../../icons";
import { Button, ContextMenu, EmptyState, RumahlSearchField } from "@rumahl/ui/components";
import { pinRuntimeSubapp, useRuntimeSubapps } from "../../apps/runtime-subapps";
import { useShellApps, type ShellApp } from "../../apps/useShellApps";
import { useI18n } from "../../i18n";
import { useWorkspace } from "../../preferences/Workspace";
import { useStartMenuPreferences } from "../../preferences/start-menu";
import { RumahlMark } from "../../components/RumahlMark";
import { useShell } from "../ShellContext";
import { useAppRuntimeStatuses } from "../use-app-runtime";

export function StartMenu({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const { open } = useShell();
  const apps = useShellApps({ includeDisabled: true });
  const { effective, save } = useWorkspace();
  const { owner } = useRuntimeSubapps();
  const { statusIndicators, runtimeStates, statusFor, runtimeAction } = useAppRuntimeStatuses(apps);
  const { preferences: startMenu } = useStartMenuPreferences();
  const recents = useRecents();
  const [query, setQuery] = useState("");
  const [folder, setFolder] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ appId: string; x: number; y: number } | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (!startMenu.showFolders) setFolder(null);
  }, [startMenu.showFolders]);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const element = dialog.current;
    element?.showModal();
    element?.querySelector<HTMLInputElement>("input[type=search]")?.focus();
    return () => { element?.close(); previous?.focus(); };
  }, []);
  const recentApps = useMemo(() => {
    const seen = new Set<string>();
    const result: ShellApp[] = [];
    for (const path of recents) {
      const app = resolveRecentApp(path, apps);
      if (app && !seen.has(app.id)) { seen.add(app.id); result.push(app); }
    }
    return result.slice(0, 4);
  }, [recents, apps]);
  const currentFolder = effective.folders.find((item) => item.id === folder);
  const normalized = query.trim().toLocaleLowerCase();
  const visible = apps.filter((app) => {
    if (normalized) return `${app.title} ${app.id}`.toLocaleLowerCase().includes(normalized);
    if (currentFolder) return currentFolder.apps.includes(app.id);
    return true;
  }).sort((left, right) => left.title.localeCompare(right.title));
  const menuApp = apps.find(app => app.id === menu?.appId);
  const inFolder = effective.folders.some(item => item.apps.includes(menuApp?.id ?? ""));
  const hidden = menuApp ? effective.desktop.hidden.includes(menuApp.id) : false;
  const onDesktop = menuApp && !menuApp.desktopHidden && !hidden && !inFolder;

  async function addToDesktop(app: ShellApp) {
    if (inFolder || hidden) {
      const saved = await save("device", {
        ...effective,
        folders: effective.folders.map(item => ({ ...item, apps: item.apps.filter(id => id !== app.id) })),
        desktop: { ...effective.desktop, hidden: effective.desktop.hidden.filter(id => id !== app.id) }
      });
      if (!saved) return;
    }
    if (app.subapp && owner) pinRuntimeSubapp(owner, app.subapp.parent, app.subapp.id, true);
  }

  return <dialog ref={dialog} className="start-menu" aria-label={t("launcher.open")} onCancel={onClose}
    onKeyDown={(event) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      if (menu) setMenu(null);
      else onClose();
    }}
    onContextMenu={event => {
      if (!(event.target instanceof Element)) return;
      const tile = event.target.closest<HTMLElement>("[data-app-id]");
      if (!tile?.dataset.appId) return;
      event.preventDefault();
      const rect = tile.getBoundingClientRect();
      setMenu({ appId: tile.dataset.appId, x: event.clientX || rect.left, y: event.clientY || rect.bottom });
    }}
    onClick={(event) => { if (event.target === event.currentTarget) { const box = event.currentTarget.getBoundingClientRect(); if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) onClose(); } }}>
    <header className="start-menu__header">
      <div className="start-menu__identity">
        <span className="start-menu__mark" aria-hidden="true"><RumahlMark /></span>
        <div>
          <h2>{t("nav.apps")}</h2>
          <p>{t("launcher.allApps")}</p>
        </div>
      </div>
      <Button className="start-menu__close" type="button" variant="ghost" size="sm" onClick={onClose} aria-label={t("launcher.close")}><WindowCloseIcon aria-hidden="true" /></Button>
    </header>
    <div className="start-menu__search">
      <RumahlSearchField aria-label={t("launcher.search")} clearLabel={t("launcher.clearSearch")}
        value={query} onValueChange={value => { setQuery(value); setFolder(null); }} placeholder={t("launcher.searchPlaceholder")} />
    </div>
    <div className="start-menu__body">
      {startMenu.showRecent && !normalized && !currentFolder && recentApps.length > 0 ? <section className="start-menu__section start-menu__section--recent">
        <div className="start-menu__section-head"><h3>{t("launcher.recent")}</h3></div>
        <div className="app-grid">{recentApps.map((app) => <AppTile minimal app={app} key={app.id} onNavigate={onClose} {...(statusIndicators ? { status: statusFor(app) } : {})} />)}</div>
      </section> : null}
      {!normalized && currentFolder ? <button className="start-menu__back" type="button" onClick={() => setFolder(null)}>{t("workspace.back")} · {currentFolder.name}</button> : null}
      <section className="start-menu__section">
        <div className="start-menu__section-head">
          <h3>{currentFolder ? currentFolder.name : normalized ? t("launcher.searchResults") : t("launcher.allApps")}</h3>
        </div>
        <div className="app-grid">
          {startMenu.showFolders && !normalized && !currentFolder ? effective.folders.map((item) => <button className="app-tile start-menu__folder" key={item.id} type="button" onClick={() => setFolder(item.id)}>
            <span className="app-tile__icon folder-preview" aria-hidden="true">{item.apps.slice(0, 9).map((id) => {
              const app = apps.find((candidate) => candidate.id === id);
              return app ? <span key={id}><AppIcon app={app} /></span> : null;
            })}</span><span>{item.name}</span>
          </button>) : null}
          {visible.map((app) => <AppTile minimal app={app} key={app.id} onNavigate={onClose} {...(statusIndicators ? { status: statusFor(app) } : {})} />)}
        </div>
        {visible.length === 0 ? <EmptyState announce title={t("launcher.noResults")} icon={<SearchIcon />} /> : null}
      </section>
    </div>
    <footer className="start-menu__footer">
      <span className="start-menu__footer-hint">{t("store.appCount", { count: visible.length + (startMenu.showFolders && !normalized && !currentFolder ? effective.folders.length : 0) })}</span>
      <Button className="start-menu__settings" type="button" variant="secondary" size="sm" onClick={() => { open("/settings"); onClose(); }}>{t("nav.settings")}</Button>
    </footer>
    {menu && menuApp ? <ContextMenu open x={menu.x} y={menu.y} portalContainer={dialog.current}
      label={menuApp.title} onClose={() => setMenu(null)}
      items={[
        ...(menuApp.runtime === "container" && menuApp.installationId ? [
          { id: "start", label: t("settings.appStart"), icon: <PlayIcon />, disabled: (runtimeStates[menuApp.id] ?? "unknown") === "running",
            onSelect: () => { void runtimeAction(menuApp, "start"); } },
          { id: "stop", label: t("settings.appStop"), icon: <StopIcon />, disabled: (runtimeStates[menuApp.id] ?? "unknown") !== "running",
            onSelect: () => { void runtimeAction(menuApp, "stop"); } },
          { id: "restart", label: t("settings.appRestart"), icon: <RefreshIcon />, disabled: (runtimeStates[menuApp.id] ?? "unknown") !== "running",
            onSelect: () => { void runtimeAction(menuApp, "restart"); } }
        ] : []),
        { id: "add-to-desktop", label: t("desktop.menu.add"), disabled: !menuApp.launchable || !!onDesktop,
          onSelect: () => { void addToDesktop(menuApp); } }
      ]} /> : null}
  </dialog>;
}
