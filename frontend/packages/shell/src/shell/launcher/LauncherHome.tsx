import { hasOsAppDrag, hasOsDrag, readOsDrag, writeOsDrag } from "../os-drag";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent } from "react";
import { createPortal } from "react-dom";
import { LayoutGroup, motion, useMotionValue } from "motion/react";
import { AppIcon, AppTile } from "../../apps/AppTile";
import { formatAppActionError, uninstallApp } from "../../apps/client";
import { CATALOG_REFRESH_EVENT } from "../../apps/AppCatalog";
import { useShellApps, type ShellApp } from "../../apps/useShellApps";
import { useI18n } from "../../i18n";
import { useWorkspace } from "../../preferences/Workspace";
import { useSafeMode } from "../../preferences/safe-mode";
import { useShell } from "../ShellContext";
import { useAppRuntimeStatuses } from "../use-app-runtime";
import { useClock } from "../clock";
import { CheckIcon, EditIcon, PlayIcon, RefreshIcon, SearchIcon, StopIcon, WarningTriangleIcon } from "../../icons";
import { Button, EmptyState, PageIndicator, RumahlSearchField } from "@rumahl/ui/components";
import { createCellStore, gridMetrics, moveCells, resolveCells, useGridSize, type GridCell, type GridSpan } from "../desktop/free-grid";
import { useDashboardWidgets } from "../desktop/DesktopWidgets";
import { ResizableWidget } from "../desktop/ResizableWidget";
import { useGridSelection } from "../desktop/useGridSelection";
import { applyOrder, useLauncherOrder } from "./launcher-order";
import { LauncherMenu, type LauncherMenuItem } from "./LauncherMenu";
import { DropFlightGhost, motionDisabled, pointerRect, rectOf, runFolderViewTransition, useAppReturnHighlight, useDropFlight } from "../folder-motion";
import { TruncatedName } from "../../components/TruncatedName";

/** Nominal springboard cell (content + gap) used by the free grid. */
const CELL = { width: 92, height: 104 };
const MOBILE_CELL = { width: 80, height: 100 };
const GAP = 12;
const MOBILE_GAP = 8;
const FOLDER_EASE = [0.22, 0.61, 0.36, 1] as const;

/** Fallback page grid until the board has been measured (also used in tests). */
const UNMEASURED = { cols: 6, rows: 5 };

/** Grid cells of every springboard item; the layout adapts to the container. */
const launcherCells = createCellStore("rumahl.launcher.cells");
const PAGE_COUNT = "@pages";
const MAX_MANUAL_PAGES = 60;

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
  const { open, snapshot, live, mode, glassActive } = useShell();
  const glassClass = glassActive ? " launcher-glass-control rumahl-glass-host" : "";
  const glassMaterial = glassActive ? "bar" : undefined;
  const phone = mode === "mobile";
  const allApps = useShellApps();
  const safeMode = useSafeMode();
  // Safe mode keeps third-party apps stopped.
  const apps = useMemo(() => (safeMode ? allApps.filter((app) => app.system) : allApps), [allApps, safeMode]);
  const { statusIndicators, runtimeStates, statusFor, runtimeAction } = useAppRuntimeStatuses(apps);
  const launcherTile = (app: ShellApp, key?: string) => <AppTile key={key} app={app} minimal {...(statusIndicators ? { status: statusFor(app) } : {})} />;
  const { effective, save } = useWorkspace();
  const dashboardWidgets = useDashboardWidgets();
  const visibleWidgets = useMemo(() => effective.desktop.widgets ? dashboardWidgets : [], [dashboardWidgets, effective.desktop.widgets]);
  const widgetById = useMemo(() => new Map(visibleWidgets.map((widget) => [widget.id, widget])), [visibleWidgets]);
  const storedCells = launcherCells.use();
  const widgetSpans = useMemo<Record<string, GridSpan>>(
    () => Object.fromEntries(visibleWidgets.map((widget) => [widget.id, storedCells[widget.id]?.span ?? widget.span])),
    [visibleWidgets, storedCells]
  );
  const order = useLauncherOrder();
  const [query, setQuery] = useState("");
  const [folder, setFolder] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [page, setPage] = useState(0);
  const [direction, setDirection] = useState<"left" | "right">();
  const [dragId, setDragId] = useState<string | null>(null);
  const dragCell = useRef<HTMLElement | null>(null);
  const dragDelta = useRef({ dx: 0, dy: 0 });
  const [dropFolder, setDropFolder] = useState<string | null>(null);
  const [osDragging, setOsDragging] = useState(false);
  const [osDragApp, setOsDragApp] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [outDrag, setOutDrag] = useState<null | { id: string; width: number; height: number; outside: boolean }>(null);
  const outX = useMotionValue(0);
  const outY = useMotionValue(0);
  const motionOff = motionDisabled();
  const outGesture = useRef<null | { pointer: number; x: number; y: number; rect: DOMRect }>(null);
  const outDragRef = useRef<null | { folderId: string; appId: string; closed: boolean }>(null);
  const outCleanup = useRef<null | (() => void)>(null);
  const { flight: dropFlight, play: playDropFlight } = useDropFlight(460);
  const { returningApp, highlightReturningApp } = useAppReturnHighlight(380);
  const [menu, setMenu] = useState<null | { x: number; y: number; appId?: string; folderId?: string; widgetId?: string }>(null);
  const [pendingUninstall, setPendingUninstall] = useState<ShellApp | null>(null);
  const [uninstalling, setUninstalling] = useState(false);
  const [uninstallError, setUninstallError] = useState<string | null>(null);
  useEffect(() => {
    if (!pendingUninstall) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || uninstalling) return;
      event.preventDefault();
      event.stopPropagation();
      setPendingUninstall(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [pendingUninstall, uninstalling]);
  const now = useClock();
  const press = useRef<null | { timer: number; x: number; y: number }>(null);
  const swipe = useRef<null | { pointer: number; x: number; y: number }>(null);
  const material = useShellMaterial();
  const board = useRef<HTMLDivElement>(null);
  const selection = useGridSelection();
  const suppressClick = useRef(false);
  const touch = useRef(false);
  const gesture = useRef<null | { id: string; moved: boolean; pointer: number; x: number; y: number; folder: string | null; element: HTMLElement }>(null);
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
      outCleanup.current?.();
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
  const stepX = unit.width + unitGap, stepY = unit.height + unitGap;
  const gridOffset = Math.max(0, (size.width - (cols * stepX - unitGap)) / 2);
  const cellOf = useMemo(() => {
    const saved: Record<string, GridCell> = {};
    let lastSavedPage = 0;
    for (const id of items) {
      const cell = storedCells[id];
      if (!cell) continue;
      const savedPage = cell.page ?? Math.floor(cell.row / pageRows);
      if (!Number.isInteger(savedPage) || savedPage < 0 || savedPage > Math.max(MAX_MANUAL_PAGES, items.length) || !Number.isFinite(cell.col) || !Number.isFinite(cell.row)) continue;
      lastSavedPage = Math.max(lastSavedPage, savedPage);
      const localRow = cell.page === undefined ? cell.row % pageRows : cell.row;
      const spanRows = Math.min(pageRows, widgetSpans[id]?.rows ?? 1);
      saved[id] = { col: cell.col, row: savedPage * pageRows + Math.min(Math.max(0, localRow), pageRows - spanRows) };
    }
    const units = items.reduce((sum, id) => {
      const span = widgetSpans[id];
      return sum + (span ? Math.min(cols, span.cols) * Math.min(pageRows, span.rows) : 1);
    }, 0);
    let pages = Math.max(lastSavedPage + 1, Math.ceil(units / (cols * pageRows)));
    let cells = resolveCells(items, saved, cols, pages * pageRows, "row", widgetSpans, undefined, pageRows);
    // Area alone cannot predict whether the widgets fit into the remaining slots.
    while (Object.keys(cells).length < items.length) {
      pages += 1;
      cells = resolveCells(items, saved, cols, pages * pageRows, "row", widgetSpans, undefined, pageRows);
    }
    // Centre a short last row of app icons on whole cells so the first drag
    // doesn't shift its neighbours. Widget slots keep their explicit alignment.
    const remainder = items.length % cols;
    if (remainder && !items.some(id => storedCells[id] || widgetById.has(id))) {
      for (const id of items.slice(-remainder)) cells[id]!.col += Math.floor((cols - remainder) / 2);
    }
    return cells;
  }, [items, storedCells, cols, pageRows, widgetSpans, widgetById]);
  const pageCount = Object.values(cellOf).reduce(
    (count, cell) => Math.max(count, Math.floor(cell.row / pageRows) + 1),
    Math.max(1, storedCells[PAGE_COUNT]?.row ?? 1)
  );
  const activePage = Math.min(page, pageCount - 1);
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
    host.style.setProperty("--placement-step-x", `${stepX}px`);
    host.style.setProperty("--placement-step-y", `${stepY}px`);
    host.style.setProperty("--placement-offset", `${gridOffset}px`);
    for (const element of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
      const id = element.dataset.gridId;
      const cell: GridCell | undefined = id ? cellOf[id] : undefined;
      if (!id || !cell) continue;
      const row = cell.row - activePage * pageRows;
      element.style.position = "absolute";
      const dragging = dragId === id;
      const settling = element.hasAttribute("data-settling");
      element.style.left = `${cell.col * stepX + gridOffset}px`;
      element.style.top = `${row * stepY}px`;
      element.style.zIndex = dragging || settling ? "25" : "";
      element.toggleAttribute("data-dragging", dragging);
      if (!dragging && !settling) {
        element.style.removeProperty("--launcher-drag-transform");
        element.style.removeProperty("will-change");
      }
      const span = widgetSpans[id];
      if (span) {
        const spanCols = Math.max(1, Math.min(span.cols, cols));
        const spanRows = Math.max(1, Math.min(span.rows, pageRows));
        element.style.width = `${spanCols * stepX - unitGap}px`;
        element.style.height = `${spanRows * stepY - unitGap}px`;
      } else {
        element.style.removeProperty("width");
        element.style.removeProperty("height");
      }
    }
  }, [pageItems, cellOf, activePage, pageRows, dragId, stepX, stepY, gridOffset, unit.width, unit.height, normalized, widgetSpans, cols, unitGap]);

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

  function showPage(index: number) {
    if (index === activePage || index < 0) return;
    setDirection(index > activePage ? "left" : "right");
    setPage(index);
  }

  function step(delta: number) {
    showPage(Math.min(activePage + delta, pageCount - 1));
  }

  function saveCells(cells: Record<string, GridCell>) {
    launcherCells.setMany(Object.fromEntries(Object.entries(cells).map(([id, cell]) => [
      id, { col: cell.col, row: cell.row % pageRows, page: Math.floor(cell.row / pageRows) }
    ])));
  }

  function addPage() {
    if (pageCount >= MAX_MANUAL_PAGES) return;
    saveCells(cellOf);
    launcherCells.set(PAGE_COUNT, { col: 0, row: pageCount + 1 });
    showPage(pageCount);
  }

  function removeEmptyPage() {
    if (pageCount <= 1 || pageItems.length) return;
    saveCells(Object.fromEntries(Object.entries(cellOf).map(([id, cell]) => [
      id, cell.row >= (activePage + 1) * pageRows ? { ...cell, row: cell.row - pageRows } : cell
    ])));
    launcherCells.set(PAGE_COUNT, { col: 0, row: pageCount - 1 });
    setPage(Math.min(activePage, pageCount - 2));
  }

  function moveToPage(id: string, destination: number, target?: GridCell) {
    const origin = cellOf[id];
    if (!origin) return;
    const firstRow = destination * pageRows;
    const next = moveCells(cellOf, new Set([id]), id, {
      col: target?.col ?? origin.col, row: firstRow + (target?.row ?? origin.row % pageRows)
    }, cols, pageRows, firstRow, widgetSpans);
    if (next !== cellOf) {
      saveCells(next);
      showPage(destination);
    }
  }

  function pageActions(id: string): LauncherMenuItem[] {
    const cell = cellOf[id];
    if (!cell) return [];
    const source = Math.floor(cell.row / pageRows);
    return [-1, 1].flatMap(delta => {
      const destination = source + delta;
      return destination < 0 || destination >= pageCount ? [] : [{
        label: t("launcher.moveToPage", { page: destination + 1 }),
        onSelect: () => moveToPage(id, destination)
      }];
    });
  }

  function persistFolders(folders: typeof effective.folders) {
    void save("device", { ...effective, folders });
  }
  function newFolder() {
    const id = `folder-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
    launcherCells.set(id, { col: 0, row: 0, page: activePage });
    persistFolders([...effective.folders, { id, name: t("launcher.newFolder"), apps: [] }]);
    setFolder(id);
  }
  function removeFolder(id: string) {
    persistFolders(effective.folders.filter((item) => item.id !== id));
    if (folder === id) setFolder(null);
  }
  function fileIntoFolder(folderId: string, appId: string) {
    persistFolders(effective.folders.map((item) => ({
      ...item,
      apps: item.id === folderId
        ? (item.apps.includes(appId) ? item.apps : [...item.apps, appId])
        : item.apps.filter((id) => id !== appId)
    })));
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
  function gridItem(id: string) {
    return Array.from(board.current?.querySelectorAll<HTMLElement>(".springboard-cell[data-grid-id]") ?? [])
      .find((element) => element.dataset.gridId === id) ?? null;
  }
  function folderCell(id: string) {
    return Array.from(board.current?.querySelectorAll<HTMLElement>(".springboard-cell[data-folder-id]") ?? [])
      .find((element) => element.dataset.folderId === id) ?? null;
  }
  function openFolderAnimated(folderId: string) {
    const target = folderCell(folderId);
    if (!target) { setFolder(folderId); return; }
    target.setAttribute("data-folder-vt", "");
    runFolderViewTransition(() => {
      target.removeAttribute("data-folder-vt");
      setFolder(folderId);
    }, () => target.removeAttribute("data-folder-vt"));
  }
  function closeFolderAnimated() {
    if (!folder) return;
    const target = folderCell(folder);
    runFolderViewTransition(() => {
      target?.setAttribute("data-folder-vt", "");
      setFolder(null);
    }, () => target?.removeAttribute("data-folder-vt"));
  }
  function playAppFlight(appId: string, folderId: string, point?: { x: number; y: number }, sourceCell?: HTMLElement | null, targetCell?: HTMLElement | null) {
    const app = byId.get(appId);
    if (!app) return;
    const source = rectOf((sourceCell ?? gridItem(appId))?.querySelector(".app-tile__icon"));
    const to = rectOf((targetCell ?? folderCell(folderId))?.querySelector(".app-tile__icon"));
    if (!to) return;
    const size = source?.width ?? 58;
    const from = point ? pointerRect(point.x, point.y, size) : source;
    if (from) playDropFlight({ kind: "app", app, from, to, folderId, sourceId: appId });
  }
  function beginOutDrag(folderId: string, appId: string, event: ReactPointerEvent<HTMLElement>) {
    if (event.button !== 0 || (phone && event.pointerType === "touch" && !editing)) return;
    outCleanup.current?.();
    const rect = event.currentTarget.getBoundingClientRect();
    const pointerId = event.pointerId;
    outGesture.current = { pointer: pointerId, x: event.clientX, y: event.clientY, rect };
    outDragRef.current = { folderId, appId, closed: false };
    try { document.body.setPointerCapture?.(pointerId); } catch { /* pointer capture is optional */ }
    function cleanup() {
      window.removeEventListener("pointermove", onMove, true);
      window.removeEventListener("pointerup", onUp, true);
      window.removeEventListener("pointercancel", onCancel, true);
      try { document.body.releasePointerCapture?.(pointerId); } catch { /* already released */ }
      outCleanup.current = null;
    }
    function onMove(pointerEvent: globalThis.PointerEvent) { moveOutDrag(pointerEvent); }
    function onUp(pointerEvent: globalThis.PointerEvent) {
      cleanup();
      endOutDrag(pointerEvent);
    }
    function onCancel() {
      cleanup();
      cancelOutDrag();
    }
    outCleanup.current = cleanup;
    window.addEventListener("pointermove", onMove, true);
    window.addEventListener("pointerup", onUp, true);
    window.addEventListener("pointercancel", onCancel, true);
  }
  function moveOutDrag(event: { pointerId: number; clientX: number; clientY: number }) {
    const entry = outGesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    const target = outDragRef.current;
    if (!target || Math.hypot(event.clientX - entry.x, event.clientY - entry.y) <= 6) return;
    suppressClick.current = true;
    const x = entry.rect.left + event.clientX - entry.x;
    const y = entry.rect.top + event.clientY - entry.y;
    outX.set(x);
    outY.set(y);
    const outside = !document.elementFromPoint?.(event.clientX, event.clientY)?.closest(".launcher-folder");
    if (outside && !target.closed) {
      target.closed = true;
      setFolder(null);
    }
    setOutDrag((current) => {
      if (!current) return { id: target.appId, width: entry.rect.width, height: entry.rect.height, outside };
      return current.outside === outside ? current : { ...current, outside };
    });
  }
  function endOutDrag(event: { pointerId: number; clientX: number; clientY: number }) {
    const entry = outGesture.current;
    const target = outDragRef.current;
    if (!entry || entry.pointer !== event.pointerId || !target) return;
    const dx = event.clientX - entry.x, dy = event.clientY - entry.y;
    outGesture.current = null;
    outDragRef.current = null;
    const inside = !target.closed && document.elementFromPoint?.(event.clientX, event.clientY)?.closest(".launcher-folder");
    if (Math.abs(dx) + Math.abs(dy) > 6 && !inside) {
      // Dropped into the background: place the app on the launcher grid and
      // close the folder so it can be positioned freely.
      suppressClick.current = true;
      const box = board.current?.getBoundingClientRect();
      const point = { col: Math.floor((event.clientX - (box?.left ?? 0) - gridOffset) / stepX), row: Math.floor((event.clientY - (box?.top ?? 0)) / stepY) + activePage * pageRows };
      saveCells(cellOf);
      launcherCells.set(target.appId, {
        col: Math.max(0, Math.min(cols - 1, point.col)),
        row: Math.max(0, Math.min(pageRows - 1, point.row - activePage * pageRows)),
        page: activePage
      });
      removeFromFolder(target.folderId, target.appId);
      setFolder(null);
      highlightReturningApp(target.appId);
    }
    setOutDrag(null);
  }
  function cancelOutDrag() {
    const target = outDragRef.current;
    outGesture.current = null;
    outDragRef.current = null;
    if (target?.closed) setFolder(target.folderId);
    setOutDrag(null);
  }
  async function confirmUninstall() {
    if (!live || !pendingUninstall || !pendingUninstall.installationId || uninstalling) return;
    setUninstalling(true);
    setUninstallError(null);
    const controller = new AbortController();
    try {
      await uninstallApp(live.request, { id: pendingUninstall.id, installationId: pendingUninstall.installationId }, controller.signal);
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      setPendingUninstall(null);
    } catch (failure) {
      setUninstallError(formatAppActionError(t, failure));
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
          { label: t("settings.appUninstall"), icon: <WarningTriangleIcon />, danger: true, onSelect: () => { setUninstallError(null); setPendingUninstall(app); } }
        ] : []),
        ...pageActions(app.id),
        ...effective.folders.filter((folder) => folder.id !== currentFolder?.id).map((folder) => ({
          label: t("launcher.menu.moveToFolder", { name: folder.name }),
          onSelect: () => fileIntoFolder(folder.id, app.id)
        })),
        ...(currentFolder?.apps.includes(app.id) ? [{ label: t("launcher.menu.removeFromFolder"), danger: true, onSelect: () => removeFromFolder(currentFolder.id, app.id) }] : [])
      ];
    }
    if (menu.folderId) {
      const id = menu.folderId;
      return [
        { label: t("launcher.menu.openFolder"), onSelect: () => openFolderAnimated(id) },
        ...pageActions(id),
        { label: t("launcher.menu.renameFolder"), onSelect: () => setRenaming(id) },
        { label: t("launcher.menu.removeFolder"), danger: true, onSelect: () => removeFolder(id) }
      ];
    }
    if (menu.widgetId) return pageActions(menu.widgetId);
    return [
      { label: t("launcher.menu.newFolder"), onSelect: newFolder },
      { label: t("launcher.addPage"), disabled: pageCount >= MAX_MANUAL_PAGES, onSelect: addPage },
      ...(pageCount > 1 && !pageItems.length ? [{ label: t("launcher.removePage"), onSelect: removeEmptyPage }] : [])
    ];
  }
  function openMenu(event: ReactMouseEvent, extra: { appId?: string; folderId?: string; widgetId?: string } = {}) {
    event.preventDefault();
    event.stopPropagation();
    if (phone && touch.current && !currentFolder && !editing) return;
    setMenu({ x: event.clientX, y: event.clientY, ...extra });
  }
  function incomingAppForFolder(folderId: string): string | undefined {
    if (dropFlight?.kind === "app" && dropFlight.folderId === folderId) return dropFlight.app?.id;
    if (dropFolder !== folderId) return undefined;
    if (dragId && byId.has(dragId)) return dragId;
    return osDragApp ?? undefined;
  }
  function folderPreview(folderItem: (typeof effective.folders)[number], incomingId?: string) {
    const incoming = incomingId && byId.has(incomingId) ? incomingId : undefined;
    const baseApps = incoming ? folderItem.apps.filter((id) => id !== incoming) : folderItem.apps;
    const previewApps = [...baseApps.slice(0, incoming ? 8 : 9), ...(incoming ? [incoming] : [])];
    const transition = motionOff ? { duration: 0 } : {
      layout: { type: "spring" as const, stiffness: 520, damping: 38, mass: 0.55 },
      opacity: { duration: 0.16, ease: FOLDER_EASE },
      scale: { type: "spring" as const, stiffness: 420, damping: 32, mass: 0.6 }
    };
    return <LayoutGroup id={`launcher-folder-${folderItem.id}`}>
      <span className="app-tile__icon folder-preview" aria-hidden="true">
        {previewApps.map((id) => {
              const app = byId.get(id);
              if (!app) return null;
              const isIncoming = id === incoming;
              return <motion.span key={id} layout={!motionOff}
                className={isIncoming ? "folder-preview__incoming" : undefined}
                initial={isIncoming ? { opacity: 0, scale: 0.65 } : false}
                animate={{
                  opacity: isIncoming ? 0.58 : 1,
                  scale: isIncoming || incoming ? 0.8 : 1
                }}
                transition={transition}>
                <AppIcon app={app} />
              </motion.span>;
            })}
      </span>
    </LayoutGroup>;
  }
  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if (event.button !== 0) return;
    if (!phone || event.pointerType !== "touch") selection.begin(event);
    if (event.pointerType !== "touch" || (editing && (event.target as Element).closest("[data-grid-id]"))) return;
    swipe.current = { pointer: event.pointerId, x: event.clientX, y: event.clientY };
    if (editing || (event.target as Element).closest(".workspace-widget")) return;
    // A long press enters edit mode.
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
    if (press.current) { window.clearTimeout(press.current.timer); press.current = null; }
    const start = swipe.current;
    swipe.current = null;
    if (!start || start.pointer !== event.pointerId || gesture.current?.moved) return;
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (Math.abs(dx) >= (phone ? 42 : 60) && Math.abs(dx) > Math.abs(dy)) {
      suppressClick.current = true;
      step(dx < 0 ? 1 : -1);
    }
  }
  function onPointerCancel() {
    selection.end();
    gesture.current = null;
    dragCell.current?.removeAttribute("data-dragging");
    dragCell.current?.style.removeProperty("--launcher-drag-transform");
    dragCell.current?.style.removeProperty("will-change");
    dragCell.current = null;
    setDragId(null);
    setDropFolder(null);
    if (press.current) { window.clearTimeout(press.current.timer); press.current = null; }
    swipe.current = null;
  }
  function onKeyDown(event: ReactKeyboardEvent) {
    if ((event.target as HTMLElement).closest("input, textarea, select")) return;
    if (event.key === "Escape" && currentFolder) { event.preventDefault(); closeFolderAnimated(); }
    else if (event.key === "Escape") { selection.setSelected(new Set()); setEditing(false); onPointerCancel(); }
    else if (event.key === "ArrowRight") { event.preventDefault(); step(1); }
    else if (event.key === "ArrowLeft") { event.preventDefault(); step(-1); }
  }

  function beginDrag(token: string, event: ReactPointerEvent<HTMLElement>) {
    touch.current = event.pointerType === "touch";
    if (event.button !== 0 || event.ctrlKey || event.shiftKey || event.metaKey || renaming === token) return;
    gesture.current = {
      id: token, moved: false, pointer: event.pointerId, x: event.clientX, y: event.clientY, folder: null,
      element: event.currentTarget as HTMLElement
    };
    const button = (event.target as Element).closest("a, button, .workspace-widget") ?? event.currentTarget;
    button.setPointerCapture?.(event.pointerId);
  }
  function elementUnderDrag(event: ReactPointerEvent) {
    const slot = event.currentTarget;
    return document.elementsFromPoint?.(event.clientX, event.clientY).find(element => !slot.contains(element));
  }
  function moveDrag(event: ReactPointerEvent) {
    const entry = gesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    const dx = event.clientX - entry.x, dy = event.clientY - entry.y;
    if (touch.current && !editing) return;
    if (entry.moved || Math.abs(dx) + Math.abs(dy) > 6) {
      if (!entry.moved) {
        entry.moved = true;
        dragCell.current = entry.element;
        entry.element.toggleAttribute("data-dragging", true);
        entry.element.style.willChange = "transform";
        setDragId(entry.id);
      }
      dragDelta.current = { dx, dy };
      dragCell.current?.style.setProperty("--launcher-drag-transform", `translate3d(${dx}px, ${dy}px, 0)`);
      const element = elementUnderDrag(event);
      const folderEl = byId.has(entry.id) ? element?.closest<HTMLElement>("[data-folder-id]") : null;
      const folder = folderEl?.dataset.folderId ?? null;
      entry.folder = folder;
      setDropFolder((current) => current === folder ? current : folder);
    }
  }
  function settleDragElement(element: HTMLElement | null, dx: number, dy: number) {
    if (!element) return;
    element.removeAttribute("data-dragging");
    element.setAttribute("data-settling", "");
    element.style.setProperty("--launcher-drag-transform", `translate3d(${dx}px, ${dy}px, 0)`);
    requestAnimationFrame(() => {
      requestAnimationFrame(() => element.style.setProperty("--launcher-drag-transform", "translate3d(0px, 0px, 0px)"));
    });
    window.setTimeout(() => {
      element.removeAttribute("data-settling");
      element.style.removeProperty("--launcher-drag-transform");
      element.style.removeProperty("will-change");
    }, 280);
  }
  function endDrag(event: ReactPointerEvent) {
    const entry = gesture.current;
    if (!entry || entry.pointer !== event.pointerId) return;
    gesture.current = null;
    const cell = dragCell.current;
    const delta = dragDelta.current;
    if (entry.moved) {
      suppressClick.current = true;
      const pager = elementUnderDrag(event)?.closest<HTMLElement>("[data-page-index]");
      const origin = cellOf[entry.id];
      const rect = board.current?.getBoundingClientRect();
      const withinBoard = rect && event.clientY >= rect.top && event.clientY <= rect.bottom;
      const edgePage = withinBoard && event.clientX < rect.left + 18 ? activePage - 1
        : withinBoard && event.clientX > rect.right - 18 ? activePage + 1 : activePage;
      let settle: { dx: number; dy: number } | null = null;
      if (pager) moveToPage(entry.id, Number(pager.dataset.pageIndex));
      else if (editing && edgePage !== activePage && edgePage >= 0 && edgePage < pageCount) moveToPage(entry.id, edgePage);
      else if (entry.folder && byId.has(entry.id)) {
        playAppFlight(entry.id, entry.folder, undefined, gridItem(entry.id), folderCell(entry.folder));
        fileIntoFolder(entry.folder, entry.id);
      }
      else if (origin) {
        const colDelta = Math.round(delta.dx / stepX);
        const rowDelta = Math.round(delta.dy / stepY);
        moveToPage(entry.id, activePage, {
          col: origin.col + colDelta,
          row: origin.row % pageRows + rowDelta
        });
        settle = { dx: delta.dx - colDelta * stepX, dy: delta.dy - rowDelta * stepY };
      }
      if (settle) settleDragElement(cell, settle.dx, settle.dy);
      else if (cell) {
        cell.removeAttribute("data-dragging");
        cell.style.removeProperty("--launcher-drag-transform");
        cell.style.removeProperty("will-change");
      }
    }
    dragCell.current = null;
    setDragId(null);
    setDropFolder(null);
  }

  return <main className={`launcher-home${currentFolder ? " is-folder-open" : ""}`}>
    <header className="launcher-top">
      {phone && editing && !normalized ? <Button className="phone-new-folder" floating type="button" aria-label={t("launcher.newFolder")} onClick={newFolder}>+</Button> : null}
      <div className="launcher-heading" data-adaptive-text="">
        <h1 className="launcher-greeting">{t(greeting)}, <span>{snapshot.user.displayName}</span></h1>
        {now ? <div className="launcher-clock"><strong>{clock}</strong><span>{date}</span></div> : null}
      </div>
      {!normalized && !currentFolder ? <Button className={`launcher-layout-toggle${glassClass}${editing ? " launcher-done" : ""}`} floating={!glassActive} type="button" data-glass-material={glassMaterial}
        data-adaptive-text="" {...(glassActive ? { "data-adaptive-glass": "true" } : {})}
        aria-label={t(editing ? "launcher.done" : "launcher.edit")} aria-pressed={editing}
        onClick={() => { setEditing(value => !value); }}>
        {editing ? <CheckIcon aria-hidden="true" /> : <EditIcon aria-hidden="true" />}
      </Button> : null}
    </header>

    {!currentFolder ? <div className={`launcher-search${glassClass}`} data-glass-material={glassMaterial}
      data-adaptive-text="" {...(glassActive ? { "data-adaptive-glass": "true" } : {})}>
      <RumahlSearchField
        floating={!glassActive}
        data-launcher-search="true"
        aria-label={t("launcher.search")}
        placeholder={t("launcher.searchPlaceholder")}
        clearLabel={t("launcher.clearSearch")}
        value={query}
        onValueChange={setQuery}
        onKeyDown={event => {
          if (event.nativeEvent.isComposing || event.key !== "Enter" || results.length !== 1 || !results[0]?.launchable) return;
          event.preventDefault();
          open(results[0].path);
        }}
      />
    </div> : null}

    {normalized ? <section className="launcher-section">
      <h2>{t("launcher.searchResults")}</h2>
      <div className="app-grid">{results.map((app) => launcherTile(app, app.id))}</div>
      {results.length === 0 ? <EmptyState announce className="launcher-empty" title={t("launcher.noResults")} icon={<SearchIcon />} /> : null}
    </section> : <div className={`launcher-board${editing ? " is-editing" : ""}`} data-placing={editing || !!dragId || undefined} data-folder-target={dropFolder ? "" : undefined} ref={board} onContextMenu={(event) => openMenu(event)}
      onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={onPointerUp} onPointerCancel={onPointerCancel} onKeyDown={onKeyDown} tabIndex={0}
      onDragOver={event => {
        if (!hasOsDrag(event.dataTransfer)) return;
        event.preventDefault();
        if (!hasOsAppDrag(event.dataTransfer)) return;
        event.dataTransfer.dropEffect = "copy";
        const target = (event.target as Element).closest<HTMLElement>("[data-folder-id]")?.dataset.folderId ?? null;
        setDropFolder((current) => current === target ? current : target);
      }}
      onDragLeave={event => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDropFolder(null); }}
      onDrop={event => {
        setDropFolder(null);
        setOsDragging(false);
        setOsDragApp(null);
        const item = readOsDrag(event.dataTransfer);
        if (item?.kind !== "app" || !cellOf[item.id]) return;
        event.preventDefault();
        const targetCell = (event.target as Element).closest<HTMLElement>("[data-folder-id]");
        const target = targetCell?.dataset.folderId;
        if (target) {
          playAppFlight(item.id, target, { x: event.clientX, y: event.clientY }, gridItem(item.id), targetCell);
          fileIntoFolder(target, item.id);
          return;
        }
        const rect = event.currentTarget.getBoundingClientRect();
        moveToPage(item.id, activePage, {
          col: Math.floor((event.clientX - rect.left - gridOffset) / stepX),
          row: Math.floor((event.clientY - rect.top) / stepY)
        });
      }}>
      <div key={activePage} className="springboard-grid" data-direction={direction} data-compact={compact || undefined}>
        {pageItems.map((token) => {
          const widget = widgetById.get(token);
          if (widget) {
            return <div key={token} data-grid-id={token} data-widget-id={token}
              className={`springboard-cell launcher-widget-cell${selection.selected.has(token) ? " is-selected" : ""}`}
              onPointerDown={(event) => {
                if ((event.target as Element).closest("button, a, input, select, textarea")) return;
                if (editing || event.pointerType !== "touch") beginDrag(token, event);
              }}
              onPointerMove={moveDrag} onPointerUp={endDrag}
              onDragStart={(event) => event.preventDefault()}
              onContextMenu={event => openMenu(event, { widgetId: token })}
              onClickCapture={event => {
                if ((event.target as Element).closest("button, a, input, select, textarea")) return;
                const additive = event.ctrlKey || event.metaKey || event.shiftKey;
                if (!suppressClick.current && (!phone || !touch.current || editing)) selection.toggleSelected(token, additive);
                if (suppressClick.current || editing || additive || (event.detail === 1 && !touch.current)) {
                  event.preventDefault();
                  event.stopPropagation();
                  suppressClick.current = false;
                }
              }}>
              <ResizableWidget widget={widget} cell={cellOf[token]} span={widgetSpans[token]!}
                cells={cellOf} spans={widgetSpans} cols={cols} rows={pageRows} stepX={stepX} stepY={stepY} gap={unitGap}
                onActivate={onPointerCancel}
                onResize={span => {
                  saveCells(cellOf);
                  launcherCells.setSpan(token, span);
                }} />
            </div>;
          }
          const app = byId.get(token);
          const folderItem = app ? undefined : effective.folders.find((item) => item.id === token);
          if (!app && !folderItem) return null;
          return <div key={token} data-grid-id={token} data-folder-id={folderItem?.id}
            className={`springboard-cell${selection.selected.has(token) ? " is-selected" : ""}${returningApp === token ? " is-returning" : ""}${dropFlight?.kind === "app" && dropFlight.sourceId === token ? " is-filing" : ""}`}
            draggable={!!app && !editing}
            onPointerDown={event => { if (!app || editing || event.pointerType === "touch") beginDrag(token, event); }}
            onPointerMove={moveDrag} onPointerUp={endDrag}
            onDragStart={event => {
              if (!app || editing) { event.preventDefault(); return; }
              const bounds = event.currentTarget.getBoundingClientRect();
              setDropFolder(null);
              setOsDragging(true);
              setOsDragApp(app.id);
              event.dataTransfer.setDragImage(event.currentTarget, event.clientX - bounds.left, event.clientY - bounds.top);
              writeOsDrag(event.dataTransfer, { kind: "app", id: app.id });
            }}
            onDragEnd={() => { setDropFolder(null); setOsDragging(false); setOsDragApp(null); }}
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
                : <button className={`app-tile${dropFolder === token ? " is-drop-target" : ""}${dropFlight?.kind === "app" && dropFlight.folderId === token ? " is-absorbing" : ""}`} type="button"
                    data-drop-candidate={osDragging || (dragId && byId.has(dragId)) ? "" : undefined}
                    data-drop-label={dropFolder === token ? t("desktop.dropHere") : undefined}
                    onClick={(event) => { if (editing) { event.preventDefault(); return; } openFolderAnimated(token); }}>
                    {folderPreview(folderItem!, incomingAppForFolder(token))}<TruncatedName className="folder-tile__label" text={folderItem!.name} />
                  </button>}
          </div>;
        })}
      </div>
      {selection.marquee}
    </div>}

    {!normalized && !currentFolder ? <PageIndicator className={`workspace-pager${glassClass}`}
      data-glass-material={glassMaterial} data-single={pageCount === 1 && !editing || undefined}
      data-adaptive-text="" {...(glassActive ? { "data-adaptive-glass": "true" } : {})}
      label={t("launcher.pages")} pageLabel={index => t("launcher.page", { page: index + 1 })}
      pageCount={pageCount} activePage={activePage} onPageChange={showPage}
      onPageDragOver={(_, event) => { if (hasOsDrag(event.dataTransfer)) event.preventDefault(); }}
      onPageDrop={(index, event) => {
        const item = readOsDrag(event.dataTransfer);
        if (item?.kind !== "app" || !cellOf[item.id]) return;
        event.preventDefault();
        moveToPage(item.id, index);
      }}>
      {editing && pageCount > 1 && !pageItems.length ? <Button size="sm" floating type="button"
        aria-label={t("launcher.removePage")} title={t("launcher.removePage")} onClick={removeEmptyPage}>−</Button> : null}
      {editing && pageCount < MAX_MANUAL_PAGES ? <Button size="sm" floating type="button"
        aria-label={t("launcher.addPage")} title={t("launcher.addPage")} onClick={addPage}>+</Button> : null}
    </PageIndicator> : null}


    {currentFolder ? createPortal(<div className={`launcher-folder-overlay${outDrag?.outside ? " is-out-dragging" : ""}`} data-phone={phone || undefined} data-editing={editing || undefined} data-material={material} role="dialog" aria-label={currentFolder.name} onClick={(event) => { if (event.target === event.currentTarget) closeFolderAnimated(); }}>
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
            <button type="button" aria-label={t("launcher.closeFolder")} onClick={() => closeFolderAnimated()}>×</button>
          </div>
        </header>
        <div className="app-grid">
          {currentFolder.apps.map((id) => { const app = byId.get(id); return app ? <div key={id}
            onContextMenu={(event) => openMenu(event, { appId: id })}
            onPointerDown={(event) => beginOutDrag(currentFolder.id, id, event)}
            onDragStart={(event) => event.preventDefault()}
            onClickCapture={(event) => { if (suppressClick.current || (phone && editing)) { event.preventDefault(); event.stopPropagation(); suppressClick.current = false; } }}>
            {launcherTile(app)}</div> : null; })}
        </div>
        {currentFolder.apps.length === 0 ? <EmptyState className="launcher-empty" title={t("launcher.folderEmpty")} /> : null}
      </div>
    </div>, document.body) : null}

    {outDrag ? createPortal(
      <motion.div className={`springboard-float launcher-folder-drag${outDrag.outside ? " is-over-desktop" : ""}`}
        style={{ x: outX, y: outY, width: outDrag.width, height: outDrag.height }} aria-hidden="true">
        {byId.get(outDrag.id) ? launcherTile(byId.get(outDrag.id)!) : null}
      </motion.div>, document.body) : null}
    {outDrag?.outside ? createPortal(
      <p className="launcher-folder__drop-hint" role="status">{t("desktop.dropOnDesktop")}</p>, document.body
    ) : null}
    <DropFlightGhost flight={dropFlight} />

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
            {uninstallError ? <p className="settings-footnote" role="alert">{uninstallError}</p> : null}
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
