import { GroupContainer, GroupRow, RumahlSwitch } from "@rumahl/ui/components";
import { useTheme } from "@rumahl/ui";
import { GLASS_MATERIALS, glassColorTint, glassMaterialWithTint } from "@rumahl/ui/glass";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import { AppIcon } from "../apps/AppTile";
import { useShellApps, type ShellApp } from "../apps/useShellApps";
import { Button } from "../components/Button";
import { RumahlButtonGroup } from "../components/RumahlButtonGroup";
import { RumahlMark } from "../components/RumahlMark";
import { SettingsHeading } from "../components/SettingsHeading";
import { useGlassHost } from "../glass-engine/useGlassEngine";
import { GridIcon, WindowCloseIcon } from "../icons";
import { useI18n } from "../i18n";
import {
  addDockApp,
  defaultDockApps,
  hasDockDrag,
  isDockItemDrag,
  moveDockAppTo,
  readDockDrag,
  removeDockApp,
  resetDockApps,
  setDockEditShowOpenApps,
  setDockEditing,
  useDockEditShowOpenApps,
  useDockEditing,
  useDockLayout,
  writeDockDrag,
  type DockDragPayload,
  type DockDragSource,
  type OpenAppsDisplay
} from "../preferences/dock-layout";
import { useStartMenuPreferences } from "../preferences/start-menu";
import { resolveThemeScheme, useThemeTuning } from "../preferences/theme-tuning";
import { appForWindow, windowBelongsToLink } from "../shell/dock-model";
import { useShell } from "../shell/ShellContext";
import { useSystemMode } from "../shell/system-scheme";
import "./dock-settings.css";

export function DockGlyph() {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <rect x="3" y="15" width="18" height="5" rx="2.5" />
    <path d="M6.5 15V8.5h4V15M13.5 15V5.5h4V15" />
  </svg>;
}

function PlusIcon() {
  return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 5v14M5 12h14" /></svg>;
}

function dropIndexAt(container: HTMLElement, clientX: number): number {
  const slots = Array.from(container.querySelectorAll<HTMLElement>("[data-dock-slot]"));
  for (let index = 0; index < slots.length; index += 1) {
    const rect = slots[index]!.getBoundingClientRect();
    if (clientX < rect.left + rect.width / 2) return index;
  }
  return slots.length;
}

export function DockSettings() {
  const { t, locale } = useI18n();
  const { apps: dockIds, userApps, openAppsDisplay, setOpenAppsDisplay } = useDockLayout();
  const dockEditing = useDockEditing();
  const editShowOpenApps = useDockEditShowOpenApps();
  const startMenu = useStartMenuPreferences();
  const allApps = useShellApps();
  const { state, mode } = useShell();
  const { theme, tokens } = useTheme();
  const { tuning } = useThemeTuning();
  const systemMode = useSystemMode();
  const scheme = resolveThemeScheme(theme, tuning.mode, systemMode);
  const tint = glassColorTint(tuning.glassColor, tuning.glassTint, tokens["color.accent"] ?? "#28694c", scheme);
  const previewRef = useRef<HTMLDivElement>(null);
  useGlassHost(previewRef, glassMaterialWithTint(GLASS_MATERIALS.dock, tint));
  useLayoutEffect(() => {
    previewRef.current?.style.setProperty("--glass-tint", tint);
  }, [tint]);

  const byId = useMemo(() => new Map(allApps.map((app) => [app.id, app])), [allApps]);
  const pinned = useMemo(
    () => dockIds.map((id) => byId.get(id)).filter((app): app is ShellApp => Boolean(app)),
    [dockIds, byId]
  );
  const pinnedIds = useMemo(() => new Set(pinned.map((app) => app.id)), [pinned]);
  const appMatchesWindow = (app: ShellApp, item: (typeof state.windows)[number]) =>
    appForWindow(item, allApps)?.id === app.id || windowBelongsToLink(item, app.path);
  const windowsForApp = (app: ShellApp) => state.windows.filter((item) => appMatchesWindow(app, item));
  const editablePinned = pinned;
  const library = useMemo(() => allApps
    .filter((app) => app.launchable)
    .slice()
    .sort((left, right) => {
      if (left.id === "settings") return 1;
      if (right.id === "settings") return -1;
      return left.title.localeCompare(right.title, locale);
    }), [allApps, locale]);
  const previewOpenGroups = useMemo(() => {
    const windows = [...state.windows].sort((a, b) => a.id.localeCompare(b.id));
    const extra = windows.filter((item) => !pinned.some((app) => appMatchesWindow(app, item)));
    const groups = new Map<string, { app: ReturnType<typeof appForWindow>; count: number }>();
    for (const window of extra) {
      const app = appForWindow(window, allApps);
      const key = app?.subapp ? app.id : window.id.split("#")[0] ?? window.id;
      const group = groups.get(key);
      if (group) group.count += 1;
      else groups.set(key, { app, count: 1 });
    }
    return [...groups.entries()].map(([key, value]) => ({ key, ...value }));
  }, [state.windows, allApps, pinned]);
  const editPreviewOpen = editShowOpenApps
    ? (openAppsDisplay === "hidden" ? "grouped" : openAppsDisplay)
    : "hidden";
  const previewOpenDisplay = dockEditing ? editPreviewOpen : openAppsDisplay;

  const [drag, setDrag] = useState<DockDragPayload | null>(null);
  const [dropIndex, setDropIndex] = useState<number | null>(null);
  const [removeOver, setRemoveOver] = useState(false);
  const startRecentId = useId();
  const startFoldersId = useId();
  const editOpenId = useId();

  useEffect(() => () => setDockEditing(false), []);
  useEffect(() => {
    if (!dockEditing) return;
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      setDockEditing(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [dockEditing]);

  const canReset = userApps.length !== defaultDockApps.length || userApps.some((id, index) => id !== defaultDockApps[index]);
  const endDrag = () => {
    setDrag(null);
    setDropIndex(null);
    setRemoveOver(false);
  };

  const beginDrag = (event: DragEvent<HTMLElement>, app: ShellApp, source: DockDragSource) => {
    if (!dockEditing) {
      event.preventDefault();
      return;
    }
    writeDockDrag(event.dataTransfer, app.id, source);
    setDrag({ appId: app.id, source });
  };

  const onPreviewDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (!dockEditing || !hasDockDrag(event.dataTransfer)) return;
    event.preventDefault();
    event.stopPropagation();
    event.dataTransfer.dropEffect = isDockItemDrag(event.dataTransfer) ? "move" : "copy";
    const container = previewRef.current;
    if (container) setDropIndex(dropIndexAt(container, event.clientX));
  };

  const onPreviewDrop = (event: DragEvent<HTMLDivElement>) => {
    if (!dockEditing) return;
    const payload = readDockDrag(event.dataTransfer);
    if (!payload) return;
    event.preventDefault();
    event.stopPropagation();
    const container = previewRef.current;
    const index = container ? dropIndexAt(container, event.clientX) : editablePinned.length;
    if (payload.source === "dock") moveDockAppTo(payload.appId, index);
    else addDockApp(payload.appId, index);
    endDrag();
  };

  const onSectionDragOver = (event: DragEvent<HTMLElement>) => {
    if (!dockEditing || !isDockItemDrag(event.dataTransfer)) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    setRemoveOver(true);
  };

  const onSectionDragLeave = (event: DragEvent<HTMLElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setRemoveOver(false);
  };

  const onSectionDrop = (event: DragEvent<HTMLElement>) => {
    if (!dockEditing) return;
    const payload = readDockDrag(event.dataTransfer);
    if (payload?.source === "dock") {
      event.preventDefault();
      removeDockApp(payload.appId);
    }
    endDrag();
  };

  const onSlotKeyDown = (event: KeyboardEvent<HTMLDivElement>, app: ShellApp) => {
    if (!dockEditing) return;
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      removeDockApp(app.id);
      return;
    }
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    const ids = editablePinned.map((item) => item.id);
    const index = ids.indexOf(app.id);
    if (index < 0) return;
    if (event.key === "ArrowLeft" && index === 0) return;
    if (event.key === "ArrowRight" && index === ids.length - 1) return;
    event.preventDefault();
    const insertion = event.key === "ArrowLeft" ? index - 1
      : event.key === "ArrowRight" ? index + 2
        : event.key === "Home" ? 0
          : ids.length;
    moveDockAppTo(app.id, insertion);
  };

  const hint = removeOver
    ? t("settings.dockDropRemove")
    : dropIndex !== null
      ? t("settings.dockDropHere")
      : t("settings.dockHint");

  const openPreviewGroup = ({ key, app, count }: { key: string; app: ReturnType<typeof appForWindow>; count: number }) =>
    <button
      key={key}
      type="button"
      tabIndex={-1}
      className="dock-item dock-icon is-running is-open"
      role="listitem"
      data-dock-open={app?.id ?? key}
      title={app?.title ?? key}
      aria-label={app?.title ?? key}
    >
      {app ? <AppIcon app={app} /> : <GridIcon />}
      <i className="dock-dot" aria-hidden="true" />
      {count > 1 ? <em className="dock-count" aria-hidden="true">{count}</em> : null}
    </button>;
  const previewOpenItems = previewOpenGroups.map(openPreviewGroup);

  return <section
    className={`display-settings dock-settings${dockEditing ? " is-editing" : ""}${removeOver ? " is-remove-target" : ""}`}
    data-dock-editing={dockEditing ? "true" : undefined}
    data-drop-remove={removeOver ? "true" : undefined}
    onDragOver={onSectionDragOver}
    onDragLeave={onSectionDragLeave}
    onDrop={onSectionDrop}
  >
    <SettingsHeading title={t("settings.dock")} help={t("settings.dockHelp")} back="/settings/display" />

    <div className="dock-editor__stage">
      <div className="dock-editor__stage-head">
        {dockEditing ? <>
          <div>
            <h3 className="section-title">{t("settings.dockEditorTitle")}</h3>
            <p className="dock-editor__hint" aria-live="polite" data-active={dropIndex !== null || removeOver ? "true" : undefined}>{hint}</p>
          </div>
          <div className="dock-editor__actions">
            <Button size="sm" disabled={!canReset} onClick={resetDockApps}>{t("settings.dockReset")}</Button>
            <Button variant="primary" size="sm" onClick={() => setDockEditing(false)}>{t("settings.dockDone")}</Button>
          </div>
        </> : <>
          <div>
            <h3 className="section-title">{t("settings.dockSection")}</h3>
            <p className="dock-editor__hint">{t("settings.dockHelp")}</p>
          </div>
          <Button variant="primary" size="sm" onClick={() => setDockEditing(true)}>{t("settings.dockCustomize")}</Button>
        </>}
      </div>

      <div
        ref={previewRef}
        className={`dock os-dock dock-preview rumahl-glass-host os-dock--${mode}`}
        role="list"
        aria-label={t("settings.dockPreview")}
        data-static={!dockEditing ? "true" : undefined}
        data-drop-over={dockEditing && dropIndex !== null ? "true" : undefined}
        onDragOver={onPreviewDragOver}
        onDrop={onPreviewDrop}
      >
        {mode === "desktop" ? <button type="button" tabIndex={-1} className="dock-item dock-icon dock-start" aria-hidden="true"><RumahlMark /></button> : null}
        {dockEditing ? <>
          {editablePinned.length === 0 ? <p className="dock-editor__empty-edit">{t("settings.dockEditEmpty")}</p> : null}
          {editablePinned.map((app, gapIndex) => {
            const dropBefore = dropIndex !== null && gapIndex === dropIndex;
            return <div
              key={app.id}
              className={`dock-preview-slot${dropBefore ? " is-drop-before" : ""}${drag?.appId === app.id ? " is-dock-dragging" : ""}`}
              role="listitem"
              data-dock-slot={app.id}
              draggable
              tabIndex={0}
              title={app.title}
              aria-label={`${app.title} · ${t("settings.dockMoveHint")}`}
              onDragStart={(event) => beginDrag(event, app, "dock")}
              onDragEnd={endDrag}
              onKeyDown={(event) => onSlotKeyDown(event, app)}
            >
              <button type="button" tabIndex={-1} aria-hidden="true" draggable={false} className={`dock-item dock-icon${windowsForApp(app).length > 0 ? " is-running" : ""}`}>
                <AppIcon app={app} />
                {windowsForApp(app).length > 0 ? <i className="dock-dot" aria-hidden="true" /> : null}
              </button>
              <button
                type="button"
                className="dock-editor__slot-remove"
                draggable={false}
                aria-label={t("settings.dockRemoveApp", { name: app.title })}
                onClick={(event) => { event.stopPropagation(); removeDockApp(app.id); }}
                onPointerDown={(event) => event.stopPropagation()}
              ><WindowCloseIcon /></button>
            </div>;
          })}
        </> : <>
          {pinned.map((app) => {
            const appWindows = windowsForApp(app);
            const running = appWindows.length > 0;
            const focused = appWindows.some((window) => !window.minimized && state.focusedWindowId === window.id);
            return <button
              key={app.id}
              type="button"
              tabIndex={-1}
              className={`dock-item dock-icon${running ? " is-running" : ""}`}
              role="listitem"
              data-dock-slot={app.id}
              data-dock-app={app.id}
              data-focused={focused ? "true" : undefined}
              title={app.title}
              aria-label={app.title}
            >
              <AppIcon app={app} />
              {running ? <i className="dock-dot" aria-hidden="true" /> : null}
            </button>;
          })}
        </>}
        {previewOpenDisplay === "grouped" && previewOpenItems.length > 0 ? <span className="dock-separator" aria-hidden="true" /> : null}
        {previewOpenDisplay === "grouped" && previewOpenItems.length > 0 ? <div className="dock-windows">{previewOpenItems}</div> : null}
        {previewOpenDisplay === "inline" ? previewOpenItems : null}
      </div>

      {dockEditing ? <>
        <section className="dock-editor__edit-options">
          <GroupContainer>
            <GroupRow title={t("settings.dockEditShowOpen")} description={t("settings.dockEditShowOpenHelp")} controlId={editOpenId}>
              <RumahlSwitch id={editOpenId} checked={editShowOpenApps}
                onChange={(event) => setDockEditShowOpenApps(event.target.checked)} />
            </GroupRow>
          </GroupContainer>
        </section>
        <div className="dock-editor__library-head">
          <div>
            <h3 className="section-title">{t("settings.dockAllApps")}</h3>
            <p className="dock-editor__hint">{t("settings.dockAllAppsHelp")}</p>
          </div>
          <span className="dock-editor__count">{t("settings.dockPinnedCount", { count: pinned.length })}</span>
        </div>
        <div
          className="dock-editor__apps"
          role="list"
          aria-label={t("settings.dockAllApps")}
          data-drop-remove={removeOver ? "true" : undefined}
        >
          {library.map((app) => {
            const pinnedApp = pinnedIds.has(app.id);
            return <div
              key={app.id}
              className={`dock-editor__app${pinnedApp ? " is-pinned" : ""}${drag?.appId === app.id ? " is-dragging" : ""}`}
              role="listitem"
              data-app-id={app.id}
              draggable
              onDragStart={(event) => beginDrag(event, app, "library")}
              onDragEnd={endDrag}
            >
              <span className="settings-nav__app dock-editor__app-icon" aria-hidden="true"><AppIcon app={app} /></span>
              <span className="dock-editor__app-copy">
                <strong>{app.title}</strong>
                <small>{pinnedApp ? t("settings.dockPinned") : t("settings.dockNotPinned")}</small>
              </span>
              <button
                type="button"
                className={`dock-editor__app-action${pinnedApp ? " is-pinned" : ""}`}
                aria-label={pinnedApp ? t("settings.dockRemoveApp", { name: app.title }) : t("settings.dockAddApp", { name: app.title })}
                onClick={() => { if (pinnedApp) removeDockApp(app.id); else addDockApp(app.id); }}
              >{pinnedApp ? <WindowCloseIcon /> : <PlusIcon />}</button>
            </div>;
          })}
        </div>
      </> : <>
        <section className="dock-settings__open-apps">
          <div className="dock-editor__library-head">
            <div>
              <h3 className="section-title">{t("settings.dockOpenAppsSection")}</h3>
              <p className="dock-editor__hint">{t("settings.dockOpenAppsHelp")}</p>
            </div>
          </div>
          <div className="dock-settings__choice">
            <RumahlButtonGroup
              label={t("settings.dockOpenAppsSection")}
              value={openAppsDisplay}
              onChange={(value) => setOpenAppsDisplay(value as OpenAppsDisplay)}
              options={[
                { value: "grouped", label: t("settings.dockOpenAppsGrouped") },
                { value: "inline", label: t("settings.dockOpenAppsInline") },
                { value: "hidden", label: t("settings.dockOpenAppsHidden") }
              ]}
            />
          </div>
        </section>

        <section className="dock-settings__start">
          <div className="dock-editor__library-head">
            <div>
              <h3 className="section-title">{t("settings.startSection")}</h3>
              <p className="dock-editor__hint">{t("settings.startMenuHelp")}</p>
            </div>
            <Button size="sm" disabled={startMenu.isDefault} onClick={startMenu.reset}>{t("settings.startMenuReset")}</Button>
          </div>
          <GroupContainer>
            <GroupRow title={t("settings.startMenuRecent")} description={t("settings.startMenuRecentHelp")} controlId={startRecentId}>
              <RumahlSwitch id={startRecentId} checked={startMenu.preferences.showRecent}
                onChange={(event) => startMenu.setShowRecent(event.target.checked)} />
            </GroupRow>
            <GroupRow title={t("settings.startMenuFolders")} description={t("settings.startMenuFoldersHelp")} controlId={startFoldersId}>
              <RumahlSwitch id={startFoldersId} checked={startMenu.preferences.showFolders}
                onChange={(event) => startMenu.setShowFolders(event.target.checked)} />
            </GroupRow>
          </GroupContainer>
        </section>
      </>}
    </div>
  </section>;
}
