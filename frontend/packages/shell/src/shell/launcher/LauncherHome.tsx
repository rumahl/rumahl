import { useGridSelection } from "../desktop/useGridSelection";
import { windowBelongsToLink } from "../dock-model";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { AppIcon, AppTile } from "../../apps/AppTile";
import { controlAppRuntime, fetchAppRuntime, uninstallApp, type AppRuntime } from "../../apps/client";
import { CATALOG_REFRESH_EVENT } from "../../apps/AppCatalog";
import { restartComponent } from "../../apps/recovery-client";
import { useShellApps, type ShellApp } from "../../apps/useShellApps";
import { useAppStatusIndicators } from "../../preferences/app-status-indicators";
import { useI18n } from "../../i18n";
import { useWorkspace } from "../../preferences/Workspace";
import { useSafeMode } from "../../preferences/safe-mode";
import { useShell } from "../ShellContext";
import { useClock } from "../clock";
import { CheckIcon, EditIcon, PlayIcon, RefreshIcon, SearchIcon, StopIcon, WarningTriangleIcon } from "../../icons";
import { Button, RumahlInputGroup } from "@rumahl/ui/components";
import { createCellStore, gridMetrics, moveCells, nearestFreeCell, resolveCells, useGridSize, type GridCell, type GridSpan } from "../desktop/free-grid";
import { useDashboardWidgets, WidgetCard } from "../desktop/DesktopWidgets";
import { applyOrder, useLauncherOrder } from "./launcher-order";
import { LauncherMenu, type LauncherMenuItem } from "./LauncherMenu";

/** Nominal springboard cell (content + gap) used by the free grid. */
const CELL = { width: 92, height: 104 };
const MOBILE_CELL = { width: 80, height: 100 };
const GAP = 12;
const MOBILE_GAP = 8;

/** Fallback page grid until the board has been measured (also used in tests). */
const UNMEASURED = { cols: 6, rows: 5 };

/** Grid cells of every springboard item; the layout adapts to the container. */
const launcherCells = createCellStore("rumahl.launcher.cells");

interface DragState { id: string; x: number; y: number; moved: boolean; width: number }

/**
 * Mirrors the shell's material mode. Portaled overlays live outside `.shell`, so
 * they cannot rely on the `.shell[data-material="solid"]` rules directly.
 */
function useShellMaterial(): "solid" | "translucent" {
  const [mode, setMode] = useState<"solid" | "translucent">("translucent");
  useEffect(() => {
    const shell = document.querySelector<HTMLElement>(".shell");
    if (!shell) return;
    const sync = () => setMode(shell.dataset.material === "solid" ? "solid" : "translucent");
    sync();
    const observer = new MutationObserver(sync);
    observer.observe(shell, { attributes: true, attributeFilter: ["data-material"] });
    return () => observer.disconnect();
  }, []);
  return mode;
}

/**
 * The launcher springboard: a free grid of apps and folders across pages.
 * Items are laid out on responsive cells (never overlapping); pages are the
 * rows that fit the board, so overflow continues on the next page. Rearranging
 * works directly with a mouse or after a long press on touch — drag onto a cell to move,
 * onto a folder to file the app in. Folders open in an overlay.
 */
export function LauncherHome() {
  const { t, locale } = useI18n();
  const { open, snapshot, live, state, mode } = useShell();
  const phone = mode === "mobile";
  const allApps = useShellApps();
  const statusIndicators = useAppStatusIndicators();
  const safeMode = useSafeMode();
  // Safe mode keeps third-party apps stopped.
  const apps = useMemo(() => (safeMode ? allApps.filter((app) => app.system) : allApps), [allApps, safeMode]);
  useEffect(() => {
    if (!statusIndicators || !live) return;
    const targets = apps.filter((app) => app.runtime === "container" && app.installationId);
    if (!targets.length) { setRuntimeStates({}); return; }
    const controller = new AbortController();
    const load = () => {
      for (const app of targets) {
        fetchAppRuntime(live.request, { id: app.id, installationId: app.installationId! }, controller.signal)
          .then((value) => { if (!controller.signal.aborted) setRuntimeStates((previous) => ({ ...previous, [app.id]: value.state })); })
          .catch(() => { if (!controller.signal.aborted) setRuntimeStates((previous) => ({ ...previous, [app.id]: "unknown" })); });
      }
    };
    load();
    const timer = window.setInterval(load, 10_000);
    return () => { controller.abort(); window.clearInterval(timer); };
  }, [apps, live, statusIndicators]);
  const statusFor = (app: ShellApp): "running" | "stopped" | "unknown" => {
    if (app.runtime === "container") return runtimeStates[app.id] ?? "unknown";
    const openWindow = state.windows.some((item) => !item.minimized && windowBelongsToLink(item, app.path));
    return openWindow ? "running" : "stopped";
  };
  const launcherTile = (app: ShellApp, key?: string) => <AppTile key={key} app={app} minimal {...(statusIndicators ? { status: statusFor(app) } : {})} />;
  const { effective, save } = useWorkspace();
  const dashboardWidgets = useDashboardWidgets();
  const visibleWidgets = useMemo(() => effective.desktop.widgets ? dashboardWidgets : [], [dashboardWidgets, effective.desktop.widgets]);
  const widgetById = useMemo(() => new Map(visibleWidgets.map((widget) => [widget.id, widget])), [visibleWidgets]);
  const widgetSpans = useMemo<Record<string, GridSpan>>(
    () => Object.fromEntries(visibleWidgets.map((widget) => [widget.id, widget.span])),
    [visibleWidgets]
  );
  const order = useLauncherOrder();
  const storedCells = launcherCells.use();
  const [query, setQuery] = useState("");
  const [folder, setFolder] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [page, setPage] = useState(0);
  const [drag, setDrag] = useState<DragState | null>(null);
  const [dropFolder, setDropFolder] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [outDrag, setOutDrag] = useState<null | { id: string; x: number; y: number; width: number }>(null);
  const [runtimeStates, setRuntimeStates] = useState<Record<string, AppRuntime["state"] | "unknown">>({});
  const outGesture = useRef<null | { pointer: number; x: number; y: number; width: number }>(null);
  const outDragRef = useRef<null | { folderId: string; appId: string }>(null);
  const [menu, setMenu] = useState<null | { x: number; y: number; appId?: string; folderId?: string }>(null);
  const [pendingUninstall, setPendingUninstall] = useState<ShellApp | null>(null);
  const [uninstalling, setUninstalling] = useState(false);
  const [uninstallError, setUninstallError] = useState(false);
  const now = useClock();
  const press = useRef<null | { timer: number; x: number; y: number }>(null);
  const swipe = useRef<null | { pointer: number; x: number; y: number }>(null);
  const material = useShellMaterial();
  const board = useRef<HTMLDivElement>(null);
  const suppressClick = useRef(false);
  const selection = useGridSelection();
  const touch = useRef(false);
  const gesture = useRef<null | { id: string; group: Set<string>; moved: boolean; pointer: number; x: number; y: number; folder: string | null }>(null);
  // The results replace the board. Observe its new element after a search.
  const size = useGridSize(board, !query.trim());
  const measured = size.width > 0 && size.height > 0;
  const compact = measured && size.width <= 560;
  const unitGap = phone ? 4 : compact ? MOBILE_GAP : GAP;
  // Use the same dimensions for layout, pagination and drop targets.
  const phoneColumns = Math.max(4, Math.floor((size.width + unitGap) / 86));
  const unit = phone && measured ? {
    width: Math.floor((size.width + unitGap) / phoneColumns) - unitGap,
    // Height must not depend on available rows. Page dots change that height.
    height: size.width >= 500 ? 78 : size.width < 345 ? 88 : 96
  } : compact ? MOBILE_CELL : CELL;
  const metrics = useMemo(
    () => (measured ? gridMetrics(size.width, size.height, unit.width, unit.height, unitGap) : UNMEASURED),
    [measured, size.width, size.height, unit.width, unit.height, unitGap]
  );
  const cols = metrics.cols;
  const pageRows = Math.max(1, metrics.rows);

  // A drag suppresses the click that follows its release; any *new* pointer
  // gesture (even outside the board) must clear that flag so the next click
  // is not swallowed.
  useEffect(() => {
    const clear = (event: PointerEvent) => { suppressClick.current = false; touch.current = event.pointerType === "touch"; };
    window.addEventListener("pointerdown", clear, true);
    return () => {
      window.removeEventListener("pointerdown", clear, true);
      if (press.current) window.clearTimeout(press.current.timer);
    };
  }, []);

  const byId = useMemo(() => new Map(apps.map((app) => [app.id, app])), [apps]);
  const folderIds = useMemo(() => effective.folders.map((item) => item.id), [effective.folders]);
  const orderedTokens = useMemo(
    () => [...applyOrder([...apps.map((app) => app.id), ...folderIds], order), ...visibleWidgets.map((widget) => widget.id)],
    [apps, folderIds, order, visibleWidgets]
  );
  const filedAppIds = useMemo(() => new Set(effective.folders.flatMap((item) => item.apps)), [effective.folders]);
  const normalized = query.trim().toLocaleLowerCase();
  const currentFolder = effective.folders.find((item) => item.id === folder);

  // The board mixes apps and folders: a folder is a token that renders its own
  // tile, and the apps filed into it no longer appear on the board themselves.
  const items = useMemo(
    () => orderedTokens.filter((token) => byId.has(token) ? !filedAppIds.has(token) : true),
    [orderedTokens, byId, filedAppIds]
  );
  const pageSize = cols * pageRows;
  const totalCells = useMemo(() => items.reduce((sum, token) => {
    const span = widgetSpans[token];
    return sum + (span ? Math.max(1, span.cols) * Math.max(1, span.rows) : 1);
  }, 0), [items, widgetSpans]);
  const pageCount = useMemo(() => Math.max(1, Math.ceil(totalCells / Math.max(1, pageSize))), [totalCells, pageSize]);
  const rows = pageCount * pageRows;
  const activePage = Math.min(page, pageCount - 1);
  const stepX = unit.width + unitGap, stepY = unit.height + unitGap;
  const gridOffset = Math.max(0, (size.width - (cols * stepX - unitGap)) / 2);
  const cellOf = useMemo(() => {
    const cells = resolveCells(items, storedCells, cols, rows, "row", widgetSpans);
    // Centre a short last row of app icons on whole cells so the first drag
    // doesn't shift its neighbours. Widget slots keep their explicit alignment.
    const remainder = items.length % cols;
    if (remainder && !items.some(id => storedCells[id] || widgetById.has(id))) {
      for (const id of items.slice(-remainder)) cells[id]!.col += Math.floor((cols - remainder) / 2);
    }
    return cells;
  }, [items, storedCells, cols, rows, widgetSpans, widgetById]);
  const pageItems = useMemo(
    () => items.filter((token) => {
      const cell = cellOf[token];
      return cell ? Math.floor(cell.row / pageRows) === activePage : false;
    }),
    [items, cellOf, pageRows, activePage]
  );
  const results = normalized ? apps.filter((app) => `${app.title} ${app.id}`.toLocaleLowerCase().includes(normalized)) : [];

  // Keep the page in range when the grid grows/shrinks (resize, new apps).
  useEffect(() => {
    if (page > pageCount - 1) setPage(Math.max(0, pageCount - 1));
  }, [page, pageCount]);

  // Position items with CSSOM (the strict style-src CSP blocks a `style` prop).
  useLayoutEffect(() => {
    const host = board.current;
    if (!host) return;
    host.style.setProperty("--phone-cell-width", `${unit.width}px`);
    host.style.setProperty("--phone-cell-height", `${unit.height}px`);
    for (const element of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
      const id = element.dataset.gridId;
      const cell: GridCell | undefined = id ? cellOf[id] : undefined;
      if (!id || !cell) continue;
      const row = cell.row - activePage * pageRows;
      element.style.position = "absolute";
      element.style.left = `${cell.col * stepX + gridOffset}px`;
      element.style.top = `${row * stepY}px`;
      element.style.opacity = drag?.moved && drag.id === id ? "0" : "";
      element.style.zIndex = drag?.moved && drag.id === id ? "5" : "";
      const span = widgetSpans[id];
      if (span) {
        const spanCols = Math.max(1, Math.min(span.cols, cols));
        const spanRows = Math.max(1, Math.min(span.rows, rows));
        element.style.width = `${spanCols * stepX - unitGap}px`;
        element.style.height = `${spanRows * stepY - unitGap}px`;
      } else {
        element.style.removeProperty("width");
        element.style.removeProperty("height");
      }
    }
  }, [pageItems, cellOf, activePage, pageRows, drag?.moved, drag?.id, stepX, stepY, gridOffset, unit.width, unit.height, normalized, widgetSpans, cols, rows, unitGap]);

  const clock = now ? new Intl.DateTimeFormat(locale, { hour: "2-digit", minute: "2-digit" }).format(now) : "";
  const date = now ? new Intl.DateTimeFormat(locale, { weekday: "long", day: "numeric", month: "long" }).format(now) : "";
  const hour = now ? now.getHours() : null;
  const greeting = hour === null ? "launcher.greetingHello"
    : hour < 5 ? "launcher.greetingNight"
    : hour < 11 ? "launcher.greetingMorning"
    : hour < 14 ? "launcher.greetingNoon"
    : hour < 18 ? "launcher.greetingAfternoon"
    : hour < 22 ? "launcher.greetingEvening"
    : "launcher.greetingLateEvening";

  function step(delta: number) {
    selection.setSelected(new Set());
    setPage((value) => Math.min(Math.max(value + delta, 0), pageCount - 1));
  }

  function persistFolders(folders: typeof effective.folders) {
    void save("device", { ...effective, folders });
  }
  function newFolder() {
    const id = `folder-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
    persistFolders([...effective.folders, { id, name: t("launcher.newFolder"), apps: [] }]);
    setFolder(id);
  }
  function removeFolder(id: string) {
    persistFolders(effective.folders.filter((item) => item.id !== id));
    if (folder === id) setFolder(null);
  }
  function fileIntoFolder(folderId: string, appId: string) {
    persistFolders(effective.folders.map((item) => item.id === folderId
      ? { ...item, apps: item.apps.includes(appId) ? item.apps : [...item.apps, appId] }
      : item));
  }
  function removeFromFolder(folderId: string, appId: string) {
    persistFolders(effective.folders.map((item) => item.id === folderId
      ? { ...item, apps: item.apps.filter((id) => id !== appId) }
      : item));
  }
  function renameFolder(folderId: string, name: string) {
    const trimmed = name.trim();
    if (trimmed) persistFolders(effective.folders.map((item) => item.id === folderId ? { ...item, name: trimmed } : item));
    setRenaming(null);
  }
  function beginOutDrag(folderId: string, appId: string, event: ReactPointerEvent<HTMLElement>) {
    if (event.button !== 0 || (phone && event.pointerType === "touch" && !editing)) return;
    const width = event.currentTarget.getBoundingClientRect().width || unit.width;
    outGesture.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY, width };
    outDragRef.current = { folderId, appId };
    const link = (event.target as Element).closest("a") ?? event.currentTarget;
    link.setPointerCapture?.(event.pointerId);
  }
  function moveOutDrag(event: ReactPointerEvent) {
    const entry = outGesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    const target = outDragRef.current;
    if (!target || Math.hypot(event.clientX - entry.x, event.clientY - entry.y) <= 6) return;
    suppressClick.current = true;
    setOutDrag({ id: target.appId, width: entry.width, x: event.clientX, y: event.clientY });
  }
  function endOutDrag(event: ReactPointerEvent) {
    const entry = outGesture.current;
    const target = outDragRef.current;
    if (!entry || entry.pointer !== event.pointerId || !target) return;
    const dx = event.clientX - entry.x, dy = event.clientY - entry.y;
    outGesture.current = null;
    outDragRef.current = null;
    const inside = document.elementFromPoint?.(event.clientX, event.clientY)?.closest(".launcher-folder");
    if (Math.abs(dx) + Math.abs(dy) > 6 && !inside) {
      // Dropped into the background: place the app on the launcher grid and
      // close the folder so it can be positioned freely.
      suppressClick.current = true;
      const box = board.current?.getBoundingClientRect();
      const point = { col: Math.floor((event.clientX - (box?.left ?? 0) - gridOffset) / stepX), row: Math.floor((event.clientY - (box?.top ?? 0)) / stepY) + activePage * pageRows };
      const taken = items.map((token) => cellOf[token]).filter((value): value is GridCell => value !== undefined);
      launcherCells.setMany({ ...cellOf, [target.appId]: nearestFreeCell(point, taken, cols, Math.ceil((items.length + 1) / pageSize) * pageRows) });
      removeFromFolder(target.folderId, target.appId);
      setFolder(null);
    }
    setOutDrag(null);
  }
  async function runtimeAction(app: ShellApp, action: "start" | "stop" | "restart") {
    if (!live || !app.installationId) return;
    const controller = new AbortController();
    try {
      if (action === "restart") {
        const response = await restartComponent(live.request, "app", { appId: app.id, installationId: app.installationId });
        if (!response.ok) throw new Error("restart failed");
        setRuntimeStates((previous) => ({ ...previous, [app.id]: "running" }));
      } else {
        const value = await controlAppRuntime(live.request, { id: app.id, installationId: app.installationId }, action, controller.signal);
        setRuntimeStates((previous) => ({ ...previous, [app.id]: value.state }));
      }
    } catch {
      setRuntimeStates((previous) => ({ ...previous, [app.id]: "unknown" }));
    }
  }
  async function confirmUninstall() {
    if (!live || !pendingUninstall || !pendingUninstall.installationId || uninstalling) return;
    setUninstalling(true);
    setUninstallError(false);
    const controller = new AbortController();
    try {
      await uninstallApp(live.request, { id: pendingUninstall.id, installationId: pendingUninstall.installationId }, controller.signal);
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      setPendingUninstall(null);
    } catch {
      setUninstallError(true);
    } finally {
      setUninstalling(false);
    }
  }
  function menuItems(): LauncherMenuItem[] {
    if (!menu) return [];
    if (menu.appId) {
      const app = byId.get(menu.appId);
      if (!app) return [];
      const settingsTarget = app.managePath ?? app.settingsPath;
      const runtime = runtimeStates[app.id] ?? "unknown";
      return [
        { label: t("launcher.menu.open"), onSelect: () => open(app.path) },
        ...(settingsTarget ? [{ label: t("launcher.menu.settings"), onSelect: () => open(settingsTarget) }] : []),
        ...(app.runtime === "container" && app.installationId ? [
          { label: t("settings.appStart"), icon: <PlayIcon />, disabled: runtime === "running", onSelect: () => void runtimeAction(app, "start") },
          { label: t("settings.appStop"), icon: <StopIcon />, disabled: runtime !== "running", onSelect: () => void runtimeAction(app, "stop") },
          { label: t("settings.appRestart"), icon: <RefreshIcon />, disabled: runtime !== "running", onSelect: () => void runtimeAction(app, "restart") },
          { label: t("settings.appUninstall"), icon: <WarningTriangleIcon />, danger: true, onSelect: () => { setUninstallError(false); setPendingUninstall(app); } }
        ] : []),
        ...(currentFolder?.apps.includes(app.id) ? [{ label: t("launcher.menu.removeFromFolder"), danger: true, onSelect: () => removeFromFolder(currentFolder.id, app.id) }] : [])
      ];
    }
    if (menu.folderId) {
      const id = menu.folderId;
      return [
        { label: t("launcher.menu.openFolder"), onSelect: () => setFolder(id) },
        { label: t("launcher.menu.renameFolder"), onSelect: () => setRenaming(id) },
        { label: t("launcher.menu.removeFolder"), danger: true, onSelect: () => removeFolder(id) }
      ];
    }
    return [{ label: t("launcher.menu.newFolder"), onSelect: newFolder }];
  }
  function openMenu(event: ReactMouseEvent, extra: { appId?: string; folderId?: string } = {}) {
    event.preventDefault();
    event.stopPropagation();
    if (phone && touch.current && !currentFolder && !editing) return;
    setMenu({ x: event.clientX, y: event.clientY, ...extra });
  }
  function folderPreview(folderItem: (typeof effective.folders)[number]) {
    return <span className="app-tile__icon folder-preview" aria-hidden="true">{folderItem.apps.slice(0, 9).map((id) => { const app = byId.get(id); return app ? <span key={id}><AppIcon app={app} /></span> : null; })}</span>;
  }
  /** The tile shown for a dragged token (app or folder) in the floating preview. */
  function dragTile(token: string) {
    const widget = widgetById.get(token);
    if (widget) return <WidgetCard widget={widget} className="launcher-widget-preview" />;
    const app = byId.get(token);
    if (app) return launcherTile(app);
    const folderItem = effective.folders.find((item) => item.id === token);
    return folderItem ? <span className="app-tile">{folderPreview(folderItem)}<span>{folderItem.name}</span></span> : null;
  }

  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    if (!phone || event.pointerType !== "touch") selection.begin(event);
    if (editing || event.pointerType !== "touch") return;
    swipe.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY };
    // iOS-style: a long press enters the jiggle/edit mode.
    const timer = window.setTimeout(() => {
      press.current = null;
      swipe.current = null;
      suppressClick.current = true;
      setEditing(true);
    }, phone ? 420 : 480);
    press.current = { timer, x: event.clientX, y: event.clientY };
  }
  function onPointerMove(event: ReactPointerEvent<HTMLDivElement>) {
    selection.move(event);
    const active = press.current;
    if (active && Math.abs(event.clientX - active.x) + Math.abs(event.clientY - active.y) > 8) {
      window.clearTimeout(active.timer);
      press.current = null;
    }
  }
  function onPointerUp(event: ReactPointerEvent) {
    selection.end();
    if (press.current) { window.clearTimeout(press.current.timer); press.current = null; }
    const start = swipe.current;
    swipe.current = null;
    if (!start || start.pointer !== event.pointerId || editing) return;
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (Math.abs(dx) >= (phone ? 42 : 60) && Math.abs(dx) > Math.abs(dy)) {
      suppressClick.current = true;
      step(dx < 0 ? 1 : -1);
    }
  }
  function onPointerCancel() {
    selection.end();
    gesture.current = null;
    setDrag(null);
    setDropFolder(null);
    if (press.current) { window.clearTimeout(press.current.timer); press.current = null; }
    swipe.current = null;
  }
  function onKeyDown(event: ReactKeyboardEvent) {
    if ((event.target as HTMLElement).closest("input, textarea, select")) return;
    if (event.key === "Escape" && currentFolder) { event.preventDefault(); setFolder(null); }
    else if (event.key === "Escape") { selection.setSelected(new Set()); setEditing(false); onPointerCancel(); }
    else if (event.key === "ArrowRight") { event.preventDefault(); step(1); }
    else if (event.key === "ArrowLeft") { event.preventDefault(); step(-1); }
  }

  function beginDrag(token: string, event: ReactPointerEvent<HTMLElement>) {
    touch.current = event.pointerType === "touch";
    if (event.button !== 0 || event.ctrlKey || event.shiftKey || event.metaKey || renaming === token) return;
    const group = selection.selected.has(token) ? new Set(pageItems.filter(id => selection.selected.has(id))) : new Set([token]);
    const width = event.currentTarget.closest<HTMLElement>(".springboard-cell")?.getBoundingClientRect().width ?? unit.width;
    gesture.current = { id: token, moved: false, group, pointer: event.pointerId, x: event.clientX, y: event.clientY, folder: null };
    setDrag({ id: token, x: event.clientX, y: event.clientY, moved: false, width });
    const button = (event.target as Element).closest("a, button") ?? event.currentTarget;
    button.setPointerCapture?.(event.pointerId);
  }
  function moveDrag(event: ReactPointerEvent) {
    const entry = gesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    const dx = event.clientX - entry.x, dy = event.clientY - entry.y;
    if (touch.current && !editing) return;
    if (entry.moved || Math.abs(dx) + Math.abs(dy) > 6) {
      entry.moved = true;
      selection.setSelected(entry.group);
      const element = document.elementFromPoint?.(event.clientX, event.clientY);
      const folderEl = entry.group.size === 1 && byId.has(entry.id) ? element?.closest<HTMLElement>("[data-folder-id]") : null;
      entry.folder = folderEl?.dataset.folderId ?? null;
      setDropFolder(entry.folder);
      setDrag((previous) => previous ? { ...previous, moved: true, x: event.clientX, y: event.clientY } : previous);
    } else {
      setDrag((previous) => previous ? { ...previous, x: event.clientX, y: event.clientY } : previous);
    }
  }
  function endDrag(event: ReactPointerEvent) {
    const entry = gesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    gesture.current = null;
    if (entry.moved) {
      suppressClick.current = true;
      if (entry.folder && byId.has(entry.id)) fileIntoFolder(entry.folder, entry.id);
      else if (cellOf[entry.id]) {
        const origin = cellOf[entry.id]!;
        const target = {
          col: origin.col + Math.round((event.clientX - entry.x) / stepX),
          row: origin.row + Math.round((event.clientY - entry.y) / stepY)
        };
        launcherCells.setMany(moveCells(cellOf, entry.group, entry.id, target, cols, pageRows, activePage * pageRows, widgetSpans));
      }
    }
    setDrag(null);
    setDropFolder(null);
  }

  return <main className={`launcher-home${currentFolder ? " is-folder-open" : ""}`}>
    <header className="launcher-top">
      {phone && editing && !normalized ? <Button className="phone-new-folder" floating type="button" aria-label={t("launcher.newFolder")} onClick={newFolder}>+</Button> : null}
      <div className="launcher-heading" data-adaptive-text="">
        <h1 className="launcher-greeting">{t(greeting)}, <span>{snapshot.user.displayName}</span></h1>
        {now ? <div className="launcher-clock"><strong>{clock}</strong><span>{date}</span></div> : null}
      </div>
      {editing && !normalized ? <Button className="launcher-done" floating type="button" aria-label={t("launcher.done")}
        onClick={() => { selection.setSelected(new Set()); setEditing(false); }}><CheckIcon aria-hidden="true" /></Button> : null}
    </header>

    {!currentFolder ? <div className="launcher-search">
      <RumahlInputGroup
        floating
        type="search"
        data-launcher-search="true"
        aria-label={t("launcher.search")}
        placeholder={t("launcher.searchPlaceholder")}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || !query) return;
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            setQuery("");
          } else if (event.key === "Enter" && results.length === 1 && results[0]?.launchable) {
            event.preventDefault();
            open(results[0].path);
          }
        }}
        prefix={<SearchIcon aria-hidden="true" />}
      />
    </div> : null}

    {normalized ? <section className="launcher-section">
      <h2>{t("launcher.searchResults")}</h2>
      <div className="app-grid">{results.map((app) => launcherTile(app, app.id))}</div>
      {results.length === 0 ? <p role="status" className="launcher-empty">{t("launcher.noResults")}</p> : null}
    </section> : <div className={`launcher-board${editing ? " is-editing" : ""}`} ref={board} onContextMenu={(event) => openMenu(event)}
      onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={onPointerCancel} onKeyDown={onKeyDown} tabIndex={0}>
      <div className="springboard-grid" data-compact={compact || undefined}>
        {pageItems.map((token) => {
          const widget = widgetById.get(token);
          if (widget) {
            return <div key={token} data-grid-id={token} data-widget-id={token}
              className={`springboard-cell launcher-widget-cell${selection.selected.has(token) ? " is-selected" : ""}`}
              onPointerDown={(event) => {
                if ((event.target as Element).closest("button, a, input, select, textarea")) return;
                if (!editing && event.pointerType !== "touch") beginDrag(token, event);
              }}
              onPointerMove={moveDrag} onPointerUp={endDrag}
              onDragStart={(event) => event.preventDefault()}
              onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); }}
              onClickCapture={(event) => {
                if ((event.target as Element).closest("button, a, input, select, textarea")) return;
                const additive = event.ctrlKey || event.metaKey || event.shiftKey;
                if (!suppressClick.current && (!phone || !touch.current || editing)) selection.toggleSelected(token, additive);
                if (suppressClick.current || editing || additive || (event.detail === 1 && !touch.current)) {
                  event.preventDefault();
                  event.stopPropagation();
                  suppressClick.current = false;
                }
              }}>
              <WidgetCard widget={widget} />
            </div>;
          }
          const app = byId.get(token);
          const folderItem = app ? undefined : effective.folders.find((item) => item.id === token);
          if (!app && !folderItem) return null;
          return <div key={token} data-grid-id={token} data-folder-id={folderItem?.id}
            className={`springboard-cell${selection.selected.has(token) ? " is-selected" : ""}`}
            onPointerDown={(event) => beginDrag(token, event)} onPointerMove={moveDrag} onPointerUp={endDrag}
            onDragStart={(event) => event.preventDefault()}
            onContextMenu={event => {
              if (!selection.selected.has(token)) selection.setSelected(new Set([token]));
              openMenu(event, app ? { appId: token } : { folderId: token });
            }}
            onClickCapture={event => {
              if (renaming === token) return;
              const additive = event.ctrlKey || event.metaKey || event.shiftKey;
              if (!suppressClick.current && (!phone || !touch.current || editing)) selection.toggleSelected(token, additive);
              if (suppressClick.current || editing || additive || (event.detail === 1 && !touch.current)) {
                event.preventDefault();
                event.stopPropagation();
                suppressClick.current = false;
              }
            }}>
            {app
              ? launcherTile(app)
              : renaming === token && !currentFolder
                ? <input className="launcher-rename" autoFocus defaultValue={folderItem!.name} maxLength={128}
                    onClick={(event) => event.stopPropagation()}
                    onBlur={(event) => renameFolder(token, event.target.value)}
                    onKeyDown={(event) => { if (event.key === "Enter") event.currentTarget.blur(); if (event.key === "Escape") setRenaming(null); }} />
                : <button className={`app-tile${dropFolder === token ? " is-drop-target" : ""}`} type="button"
                    onClick={(event) => { if (editing) { event.preventDefault(); return; } setFolder(token); }}>
                    {folderPreview(folderItem!)}<span>{folderItem!.name}</span>
                  </button>}
          </div>;
        })}
      </div>
      {selection.marquee}
    </div>}

    {!normalized && pageCount > 1 ? <nav className="launcher-pages" aria-label={t("launcher.pages")}>
      {Array.from({ length: pageCount }, (_, index) => <button key={index} type="button"
        aria-current={index === activePage ? "page" : undefined}
        aria-label={t("launcher.page", { page: index + 1 })}
        onClick={() => { selection.setSelected(new Set()); setPage(index); }} />)}
    </nav> : null}


    {currentFolder ? createPortal(<div className="launcher-folder-overlay" data-phone={phone || undefined} data-editing={editing || undefined} data-material={material} role="dialog" aria-label={currentFolder.name} onClick={(event) => { if (event.target === event.currentTarget) setFolder(null); }}>
      <div className="launcher-folder">
        <header className="launcher-folder__header">
          {renaming === currentFolder.id
            ? <input className="launcher-rename" autoFocus defaultValue={currentFolder.name} maxLength={128}
                onBlur={(event) => renameFolder(currentFolder.id, event.target.value)}
                onKeyDown={(event) => { if (event.key === "Enter") event.currentTarget.blur(); if (event.key === "Escape") setRenaming(null); }} />
            : <h2>{phone && editing
              ? <button className="phone-folder-name" type="button" aria-label={t("launcher.menu.renameFolder")} onClick={() => setRenaming(currentFolder.id)}>{currentFolder.name}</button>
              : currentFolder.name}</h2>}
          <div className="launcher-folder__actions">
            <Button className="launcher-edit" floating variant={editing ? "primary" : "secondary"} type="button" aria-pressed={editing} aria-label={t(editing ? "launcher.done" : "launcher.edit")} onClick={() => setEditing((value) => !value)}>{editing ? <CheckIcon aria-hidden="true" /> : <EditIcon aria-hidden="true" />}</Button>
            <button type="button" aria-label={t("launcher.closeFolder")} onClick={() => setFolder(null)}>×</button>
          </div>
        </header>
        <div className="app-grid">
          {currentFolder.apps.map((id) => { const app = byId.get(id); return app ? <div key={id}
            onContextMenu={(event) => openMenu(event, { appId: id })}
            onPointerDown={(event) => beginOutDrag(currentFolder.id, id, event)} onPointerMove={moveOutDrag} onPointerUp={endOutDrag} onPointerCancel={() => { outGesture.current = null; outDragRef.current = null; setOutDrag(null); }}
            onDragStart={(event) => event.preventDefault()}
            onClickCapture={(event) => { if (suppressClick.current || (phone && editing)) { event.preventDefault(); event.stopPropagation(); suppressClick.current = false; } }}>
            {launcherTile(app)}</div> : null; })}
        </div>
        {currentFolder.apps.length === 0 ? <p role="status" className="launcher-empty">{t("launcher.folderEmpty")}</p> : null}
      </div>
    </div>, document.body) : null}

    {outDrag ? createPortal(
      <div className="springboard-float" ref={(element) => { if (element) { element.style.left = `${outDrag.x}px`; element.style.top = `${outDrag.y}px`; element.style.width = `${outDrag.width}px`; } }} aria-hidden="true">
        {byId.get(outDrag.id) ? launcherTile(byId.get(outDrag.id)!) : null}
      </div>, document.body) : null}

    {drag?.moved ? createPortal(
      <div className="springboard-float" ref={(element) => { if (element) { element.style.left = `${drag.x}px`; element.style.top = `${drag.y}px`; element.style.width = `${drag.width}px`; } }} aria-hidden="true">
        {dragTile(drag.id)}
      </div>, document.body) : null}
    {pendingUninstall ? createPortal(
      <div className="app-management-modal" role="dialog" aria-modal="true" aria-labelledby="launcher-uninstall-title" onClick={(event) => { if (event.target === event.currentTarget && !uninstalling) setPendingUninstall(null); }}>
        <div className="app-management-modal__surface app-uninstall-dialog">
          <header className="app-management-modal__head">
            <div className="app-management-modal__title">
              <p className="app-management-modal__eyebrow">{pendingUninstall.title}</p>
              <h2 id="launcher-uninstall-title">{t("settings.appUninstallConfirm")}</h2>
            </div>
            <button type="button" className="app-management-modal__close" aria-label={t("settings.appClose")} disabled={uninstalling} onClick={() => setPendingUninstall(null)}>×</button>
          </header>
          <div className="app-management-modal__body">
            <p className="settings-footnote">{t("settings.appUninstallWarning")}</p>
            {uninstallError ? <p className="settings-footnote" role="alert">{t("settings.appUninstallFailed")}</p> : null}
          </div>
          <footer className="app-management-modal__foot">
            <div />
            <div className="app-management-modal__actions">
              <Button size="sm" disabled={uninstalling} onClick={() => setPendingUninstall(null)}>{t("settings.appCancel")}</Button>
              <Button size="sm" variant="danger" disabled={uninstalling} onClick={() => void confirmUninstall()}>{uninstalling ? t("settings.appUninstalling") : t("settings.appUninstall")}</Button>
            </div>
          </footer>
        </div>
      </div>,
      document.querySelector(".shell") ?? document.body
    ) : null}
    {menu ? <LauncherMenu x={menu.x} y={menu.y} items={menuItems()} onClose={() => setMenu(null)} /> : null}
  </main>;
}
