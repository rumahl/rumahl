import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent, type PointerEvent } from "react";
import { createPortal } from "react-dom";
import { AppIcon, AppTile } from "../../apps/AppTile";
import { rememberRecent } from "../../apps/recents";
import { useShellApps, type ShellApp } from "../../apps/useShellApps";
import { useI18n } from "../../i18n";
import { useShellPreferences } from "../../preferences/ShellPreferences";
import { useWorkspace } from "../../preferences/Workspace";
import { ShellLink } from "../../routing/ShellLink";
import { useShell } from "../ShellContext";
import { fileOpenMessage, useFileOpener } from "../../apps/files/openFile";
import { showToast } from "../toasts";
import { DESKTOP_FOLDER_NAME, useDesktopFiles, type DesktopFile } from "../desktop-files";
import { useSafeMode } from "../../preferences/safe-mode";
import { FileArtwork, FolderArtwork } from "../../apps/files/icons";
import { DesktopContextMenu, type DesktopMenuState } from "./DesktopContextMenu";
import { useDesktopLayout } from "./desktop-layout";
import { useDashboardWidgets, WidgetCard, type DashboardWidget } from "./DesktopWidgets";
import { createCellStore, gridMetrics, moveCells, resolveCells, useGridSize, type GridCell, type GridSpan } from "./free-grid";
import { useGridSelection } from "./useGridSelection";

/** Nominal grid cell (content + gap) used by the free desktop grid. */
const CELL = { width: 96, height: 106 };
const GAP = 6;

/** Grid cells of every desktop item; the layout adapts to the container size. */
export const desktopCells = createCellStore("rumahl.desktop.cells");

interface DesktopItem { id: string; kind: "folder" | "app" | "file" | "widget"; app?: ShellApp; folderId?: string; name: string; file?: DesktopFile; widget?: DashboardWidget }

export function DesktopHome() {
  const { t } = useI18n();
  const { state, dispatch, open, live } = useShell();
  const settings = useShellPreferences();
  const workspace = useWorkspace();
  const allApps = useShellApps();
  const safeMode = useSafeMode();
  const apps = useMemo(() => (safeMode ? allApps.filter((app) => app.system) : allApps), [allApps, safeMode]);
  const byId = useMemo(() => new Map(apps.map((app) => [app.id, app])), [apps]);
  const layout = useDesktopLayout(apps.map((app) => app.id));
  const dashboardWidgets = useDashboardWidgets();
  const visibleWidgets = useMemo(() => layout.layout.widgets ? dashboardWidgets : [], [dashboardWidgets, layout.layout.widgets]);
  const widgetSpans = useMemo<Record<string, GridSpan>>(
    () => Object.fromEntries(visibleWidgets.map((widget) => [widget.id, widget.span])),
    [visibleWidgets]
  );
  const storedCells = desktopCells.use();
  const resolveFile = useFileOpener();
  const desktopFiles = useDesktopFiles(live?.request ?? null);
  const suppressClick = useRef(false);
  const { selected, setSelected, toggleSelected, begin, move, end, marquee } = useGridSelection();
  const touch = useRef(false);
  const dragStart = useRef<{ id: string; pointer: number; x: number; y: number; group: ReadonlySet<string> } | null>(null);
  const [menu, setMenu] = useState<DesktopMenuState | null>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const [drag, setDrag] = useState<{ group: ReadonlySet<string>; dx: number; dy: number } | null>(null);
  const shortcuts = useRef<HTMLDivElement>(null);
  const size = useGridSize(shortcuts);
  // The measured shortcuts area excludes the dock and the widget columns.
  const { cols, rows: visibleRows } = gridMetrics(size.width, size.height, CELL.width, CELL.height, GAP);
  // Spread the leftover horizontal space between columns so the last column
  // (and a widget placed there) reaches the desktop edge exactly.
  const stepX = cols > 1 ? Math.max(CELL.width + GAP, (size.width - CELL.width) / (cols - 1)) : CELL.width + GAP;
  const gapX = stepX - CELL.width;

  // A drag suppresses the click that follows its release; any *new* pointer
  // gesture (even outside an icon) must clear that flag so the next click is
  // not swallowed.
  useEffect(() => {
    const clear = () => { suppressClick.current = false; };
    window.addEventListener("pointerdown", clear, true);
    return () => window.removeEventListener("pointerdown", clear, true);
  }, []);

  const currentFolder = workspace.effective.folders.find((item) => item.id === folder);
  // Apps filed into an app folder live only inside it (as on the launcher).
  const filedAppIds = useMemo(() => new Set(workspace.effective.folders.flatMap((entry) => entry.apps)), [workspace.effective.folders]);
  const visible = layout.visibleIds.map((id) => byId.get(id)).filter((app): app is ShellApp => app !== undefined).filter((app) => !filedAppIds.has(app.id));
  const hidden = layout.layout.hidden.map((id) => byId.get(id)).filter((app): app is ShellApp => app !== undefined);
  const menuApp = menu?.appId ? byId.get(menu.appId) : undefined;

  const items = useMemo<DesktopItem[]>(() => {
    const list: DesktopItem[] = [];
    for (const entry of workspace.effective.folders) list.push({ id: `folder:${entry.id}`, kind: "folder", folderId: entry.id, name: entry.name });
    for (const app of visible) list.push({ id: app.id, kind: "app", app, name: app.title });
    for (const file of desktopFiles.files) list.push({ id: `file:${file.id}`, kind: "file", name: file.name, file });
    for (const widget of visibleWidgets) list.push({ id: widget.id, kind: "widget", widget, name: widget.title });
    return list;
  }, [workspace.effective.folders, visible, desktopFiles.files, visibleWidgets]);
  // Enough rows to hold every item (widgets consume their full multi-cell slot).
  const cellUnits = items.reduce((sum, item) => {
    const span = item.kind === "widget" ? widgetSpans[item.id] : undefined;
    return sum + (span ? Math.min(span.cols, cols) * Math.min(span.rows, 2) : 1);
  }, 0);
  const rows = Math.max(visibleRows, 2, Math.ceil(cellUnits / Math.max(1, cols)) + 1);
  // New widgets start on the right side, stacked like the old widget rail,
  // until the user moves them to any free desktop slot.
  const preferredCells = useMemo<Record<string, GridCell>>(() => {
    const map: Record<string, GridCell> = {};
    if (!visibleWidgets.length) return map;
    let col = Math.max(0, cols - 2);
    let row = 0;
    for (const widget of visibleWidgets) {
      const spanCols = Math.max(1, Math.min(widget.span.cols, cols));
      const spanRows = Math.max(1, Math.min(widget.span.rows, rows));
      if (row + spanRows > rows) { col = Math.max(0, col - 2); row = 0; }
      const startCol = Math.max(0, Math.min(col + 2 - spanCols, cols - spanCols));
      map[widget.id] = { col: startCol, row: Math.min(row, rows - spanRows) };
      row += spanRows;
    }
    return map;
  }, [visibleWidgets, cols, rows]);
  // Column-major like the macOS desktop: fill top-to-bottom, then the next column.
  const effective = useMemo(() => resolveCells(items.map((item) => item.id), storedCells, cols, rows, "column", widgetSpans, preferredCells), [items, storedCells, cols, rows, widgetSpans, preferredCells]);

  // Close the opened folder with Escape.
  useEffect(() => {
    if (!currentFolder) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") setFolder(null); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [currentFolder]);

  // Position every item with CSSOM: the shell's strict style-src CSP blocks an
  // inline `style` attribute, so positions are set through `element.style`.
  useLayoutEffect(() => {
    const host = shortcuts.current;
    if (!host) return;
    const stepY = CELL.height + GAP;
    for (const element of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
      const id = element.dataset.gridId;
      if (!id) continue;
      const dragging = drag?.group.has(id) ? drag : null;
      const cell: GridCell | undefined = effective[id];
      const point = { x: (cell?.col ?? 0) * stepX + (dragging?.dx ?? 0), y: (cell?.row ?? 0) * stepY + (dragging?.dy ?? 0) };
      element.style.position = "absolute";
      element.style.left = `${point.x}px`;
      element.style.top = `${point.y}px`;
      element.style.zIndex = dragging ? "5" : "";
      const span = widgetSpans[id];
      if (span) {
        const spanCols = Math.max(1, Math.min(span.cols, cols));
        const spanRows = Math.max(1, Math.min(span.rows, rows));
        element.style.width = `${spanCols * CELL.width + (spanCols - 1) * gapX}px`;
        element.style.height = `${spanRows * CELL.height + (spanRows - 1) * GAP}px`;
      } else {
        element.style.removeProperty("width");
        element.style.removeProperty("height");
      }
    }
  }, [items, effective, drag, widgetSpans, cols, rows, stepX, gapX]);

  function navigate(app: ShellApp) {
    rememberRecent(app.path);
    open(app.path);
  }

  function openFile(file: DesktopFile) {
    if (file.directory) {
      const query = new URLSearchParams({ path: `rumahl://home/${DESKTOP_FOLDER_NAME}/${file.name}` });
      open(`/app/files?${query}`);
      return;
    }
    const result = resolveFile(file);
    if ("error" in result) {
      showToast({ title: t("files.title"), message: fileOpenMessage(result.error, t), variant: "warning" });
      return;
    }
    open(result.path);
  }

  function selectItem(id: string, event: MouseEvent) {
    if (suppressClick.current) { event.preventDefault(); return false; }
    const additive = event.metaKey || event.ctrlKey || event.shiftKey;
    toggleSelected(id, additive);
    if (additive || (event.detail === 1 && !touch.current)) { event.preventDefault(); return false; }
    return true;
  }

  function onIconKeyDown(app: ShellApp, event: ReactKeyboardEvent) {
    if (event.key !== "Enter" && event.key !== " ") return;
    if (event.metaKey || event.ctrlKey) { event.preventDefault(); toggleSelected(app.id, true); }
  }

  function beginFreeDrag(id: string, event: PointerEvent<HTMLElement>) {
    touch.current = event.pointerType === "touch";
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey) return;
    const group = selected.has(id) ? selected : new Set([id]);
    dragStart.current = { id, pointer: event.pointerId, x: event.clientX, y: event.clientY, group };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  }
  function movePointer(event: PointerEvent<HTMLDivElement>) {
    const start = dragStart.current;
    if (!start || start.pointer !== event.pointerId) { move(event); return; }
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (!suppressClick.current && Math.abs(dx) + Math.abs(dy) < 6) return;
    suppressClick.current = true;
    setSelected(start.group);
    setDrag({ group: start.group, dx, dy });
  }
  function endPointer(event: PointerEvent<HTMLDivElement>) {
    end();
    const start = dragStart.current;
    if (!start || start.pointer !== event.pointerId) return;
    dragStart.current = null;
    setDrag(null);
    const origin = effective[start.id];
    if (!origin || !suppressClick.current || event.type === "pointercancel") return;
    const target = {
      col: origin.col + Math.round((event.clientX - start.x) / stepX),
      row: origin.row + Math.round((event.clientY - start.y) / (CELL.height + GAP))
    };
    desktopCells.setMany(moveCells(effective, start.group, start.id, target, cols, rows, 0, widgetSpans));
  }

  function openShortcutsMenu(event: MouseEvent) {
    event.preventDefault();
    setMenu({ x: event.clientX, y: event.clientY });
  }

  function saveArrangement() {
    void workspace.save(settings.scope, {
      ...workspace.effective,
      windows: state.windows.filter((w) => w.location && !w.streamId).slice(0, 32).map((w) => ({
        location: w.location!, rect: w.rect ?? { x: 36, y: 24, width: 760, height: 540 }, placement: w.placement ?? "floating", minimized: w.minimized
      }))
    });
  }

  return <main className={`desktop-home${currentFolder ? " is-folder-open" : ""}`} aria-label={t("desktop.label")} onContextMenu={openShortcutsMenu}
    onPointerDown={begin} onPointerMove={movePointer} onPointerUp={endPointer} onPointerCancel={endPointer}
    onDragOver={(event) => { if (Array.from(event.dataTransfer.types).includes("Files")) event.preventDefault(); }}
    onDrop={(event) => { const dropped = event.dataTransfer?.files; if (!dropped || dropped.length === 0) return; event.preventDefault(); for (const file of Array.from(dropped)) void desktopFiles.upload(file); }}>
    <div ref={shortcuts} className="desktop-shortcuts"
      onKeyDown={event => { if (event.key === "Escape") setSelected(new Set()); }}>
      <div className="desktop-grid" role="group" aria-label={t("desktop.shortcuts")}>
        {items.map((item) => item.kind === "folder"
          ? <button key={item.id} type="button" className={`desktop-icon desktop-app${selected.has(item.id) ? " is-selected" : ""}`} data-grid-id={item.id}
              aria-pressed={selected.has(item.id)} onPointerDown={event => beginFreeDrag(item.id, event)} onDragStart={event => event.preventDefault()}
              onClick={event => { if (selectItem(item.id, event)) setFolder(item.folderId!); }}
              onContextMenu={() => setSelected(new Set([item.id]))}>
            <span className="desktop-icon__art folder-preview" aria-hidden="true">{(workspace.effective.folders.find((entry) => entry.id === item.folderId)?.apps ?? []).slice(0, 9).map((id) => { const app = byId.get(id); return app ? <span key={id}><AppIcon app={app} /></span> : null; })}</span>
            <span className="desktop-icon__label" data-adaptive-text="" title={item.name}>{item.name}</span>
          </button>
          : item.kind === "file"
          ? <button key={item.id} type="button" className={`desktop-icon desktop-app${selected.has(item.id) ? " is-selected" : ""}`} data-grid-id={item.id}
              aria-pressed={selected.has(item.id)}
              onPointerDown={event => beginFreeDrag(item.id, event)} onDragStart={event => event.preventDefault()}
              onClick={event => { if (selectItem(item.id, event) && event.detail < 2) openFile(item.file!); }}
              onDoubleClick={event => { if (!suppressClick.current && !touch.current && !event.ctrlKey && !event.metaKey && !event.shiftKey) openFile(item.file!); }}
              onContextMenu={event => {
                event.preventDefault();
                event.stopPropagation();
                if (!selected.has(item.id)) setSelected(new Set([item.id]));
                setMenu({ x: event.clientX, y: event.clientY, file: item.file! });
              }}>
              <span className="desktop-icon__art is-file" aria-hidden="true">{item.file!.directory ? <FolderArtwork count={item.file!.children} /> : <FileArtwork className="desktop-file-art" name={item.file!.name} />}</span>
              <span className="desktop-icon__label" data-adaptive-text="" title={item.name}>{item.name}</span>
            </button>
          : item.kind === "widget"
          ? <div key={item.id} data-grid-id={item.id} className="desktop-widget-slot"
              onPointerDown={event => beginFreeDrag(item.id, event)}
              onDragStart={event => event.preventDefault()}>
              <WidgetCard widget={item.widget!} />
            </div>
          : <ShellLink
            key={item.id}
            to={item.app!.path}
            className={`desktop-icon desktop-app${selected.has(item.id) ? " is-selected" : ""}`}
            data-grid-id={item.id}
            data-app-id={item.id}
            aria-current={selected.has(item.id) ? "true" : undefined}
            draggable={false}
            onClick={event => { if (selectItem(item.id, event)) rememberRecent(item.app!.path); }}
            onKeyDown={(event) => onIconKeyDown(item.app!, event)}
            onPointerDown={(event) => beginFreeDrag(item.id, event)}
            onDragStart={(event) => event.preventDefault()}
            onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); setSelected(new Set([item.id])); setMenu({ x: event.clientX, y: event.clientY, appId: item.id }); }}
          >
            <span className={`desktop-icon__art${item.app!.system ? " is-system" : ""}`} aria-hidden="true"><AppIcon app={item.app!} /></span>
            <span className="desktop-icon__label" data-adaptive-text="" title={item.app!.title}>{item.app!.title}</span>
          </ShellLink>)}
      </div>
    </div>
    {marquee}
    <div className="desktop-wordmark" aria-hidden="true" data-adaptive-text=""><span>rumahl</span><small>{t("desktop.tagline")}</small></div>
    <DesktopContextMenu
      menu={menu}
      onOpenFile={openFile}
      appTitle={menuApp?.title}
      appSettingsPath={menuApp?.managePath ?? menuApp?.settingsPath}
      hidden={hidden}
      widgets={layout.layout.widgets}
      onClose={() => setMenu(null)}
      onOpen={(id) => { const app = byId.get(id); if (app) navigate(app); }}
      onOpenAppSettings={(path) => open(path)}
      onRemove={(id) => { layout.hide(id); setSelected(new Set()); }}
      onRestoreApp={layout.restore}
      onSave={saveArrangement}
      onRestoreLayout={workspace.requestRestore}
      onShowDesktop={() => { dispatch({ type: "minimize-all" }); open("/"); }}
      onResetLayout={() => { desktopCells.clear(); layout.reset(); }}
      onToggleWidgets={layout.toggleWidgets}
      onOpenSettings={() => open("/settings")}
    />
    {currentFolder ? createPortal(
      <div className="launcher-folder-overlay" role="dialog" aria-label={currentFolder.name}
        onContextMenu={(event) => event.preventDefault()}
        onClick={(event) => { if (event.target === event.currentTarget) setFolder(null); }}>
        <div className="launcher-folder">
          <header className="launcher-folder__header">
            <h2>{currentFolder.name}</h2>
            <div className="launcher-folder__actions">
              <button type="button" aria-label={t("workspace.back")} onClick={() => setFolder(null)}>×</button>
            </div>
          </header>
          <div className="app-grid">
            {currentFolder.apps.map((id) => { const app = byId.get(id); return app ? <div key={id}><AppTile app={app} /></div> : null; })}
          </div>
          {currentFolder.apps.length === 0 ? <p role="status" className="launcher-empty">{t("launcher.folderEmpty")}</p> : null}
        </div>
      </div>, document.body) : null}
  </main>;
}
