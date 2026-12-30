import { pinRuntimeSubapp, useRuntimeSubapps } from "../../apps/runtime-subapps";
import { hasOsDrag, hasOsFileDrag, readOsDrag, writeOsDrag } from "../os-drag";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent, type PointerEvent, type DragEvent } from "react";
import { createPortal } from "react-dom";
import { LayoutGroup, motion, useMotionValue } from "motion/react";
import { AppIcon, AppInstallCompleteBadge, AppInstallProgress, AppTile } from "../../apps/AppTile";
import { useAppCatalog } from "../../apps/AppCatalog";
import { operationStatusLabel } from "../../apps/client";
import { rememberRecent } from "../../apps/recents";
import { useShellApps, type ShellApp } from "../../apps/useShellApps";
import { useI18n } from "../../i18n";
import { useShellPreferences } from "../../preferences/ShellPreferences";
import { useWorkspace } from "../../preferences/Workspace";
import { ShellLink } from "../../routing/ShellLink";
import { useShell } from "../ShellContext";
import { useAppRuntimeStatuses } from "../use-app-runtime";
import { fileOpenMessage, useFileOpener } from "../../apps/files/openFile";
import { showToast } from "../toasts";
import { DESKTOP_FOLDER_NAME, PERSONAL_FILES_CHANGED, ensureDesktopFolder, useDesktopFiles, type DesktopFile } from "../desktop-files";
import { useSafeMode } from "../../preferences/safe-mode";
import { FileArtwork, FolderArtwork } from "../../apps/files/icons";
import { DesktopContextMenu, type DesktopMenuState } from "./DesktopContextMenu";
import { useDesktopLayout } from "./desktop-layout";
import { useDashboardWidgets, type DashboardWidget } from "./DesktopWidgets";
import { createCellStore, gridMetrics, moveCells, resolveCells, useGridSize, type GridCell, type GridSpan } from "./free-grid";
import { ResizableWidget } from "./ResizableWidget";
import { desktopGridCells, desktopGridPrefix } from "./desktop-grid-layout";
import { useGridSelection } from "./useGridSelection";
import { TruncatedName } from "../../components/TruncatedName";
import { DropFlightGhost, motionDisabled, pointerRect, rectOf, runFolderViewTransition, useAppReturnHighlight, useDropFlight } from "../folder-motion";

/** Nominal grid cell (content + gap) used by the free desktop grid. */
const CELL = { width: 96, height: 106 };
const GAP = 6;
const STEP_Y = CELL.height + GAP;
const FOLDER_EASE = [0.22, 0.61, 0.36, 1] as const;

/** Grid cells of every desktop item; the layout adapts to the container size. */
export const desktopCells = createCellStore("rumahl.desktop.cells");

interface DesktopItem { id: string; kind: "folder" | "app" | "file" | "widget"; app?: ShellApp; folderId?: string; name: string; file?: DesktopFile; widget?: DashboardWidget }

export function DesktopHome() {
  const { t } = useI18n();
  const { state, dispatch, open, live, snapshot } = useShell();
  const settings = useShellPreferences();
  const workspace = useWorkspace();
  const allApps = useShellApps();
  const { owner } = useRuntimeSubapps();
  const catalog = useAppCatalog();
  const completedAppId = catalog.completed?.appId;
  const safeMode = useSafeMode();
  const apps = useMemo(() => (safeMode ? allApps.filter((app) => app.system) : allApps), [allApps, safeMode]);
  const { statusIndicators, statusFor, runtimeAction } = useAppRuntimeStatuses(apps);
  const byId = useMemo(() => new Map(apps.map((app) => [app.id, app])), [apps]);
  const appIds = useMemo(() => apps.map(app => app.id), [apps]);
  const layout = useDesktopLayout(appIds);
  const dashboardWidgets = useDashboardWidgets();
  const visibleWidgets = useMemo(() => layout.layout.widgets ? dashboardWidgets : [], [dashboardWidgets, layout.layout.widgets]);
  const resolveFile = useFileOpener();
  const desktopFiles = useDesktopFiles(live?.request ?? null);
  const suppressClick = useRef(false);
  const { selected, setSelected, toggleSelected, begin, move, end, marquee } = useGridSelection();
  const touch = useRef(false);
  const dragStart = useRef<{ id: string; pointer: number; x: number; y: number; layout: string; group: ReadonlySet<string> } | null>(null);
  const [menu, setMenu] = useState<DesktopMenuState | null>(null);
  const [folder, setFolder] = useState<string | null>(null);
  const [draggingIds, setDraggingIds] = useState<ReadonlySet<string> | null>(null);
  const dragElements = useRef<Map<string, HTMLElement>>(new Map());
  const dragOffsetNow = useRef({ dx: 0, dy: 0 });
  const shortcuts = useRef<HTMLDivElement>(null);
  const grid = useRef<HTMLDivElement>(null);
  const uploadInput = useRef<HTMLInputElement>(null);
  const [renamingFolder, setRenamingFolder] = useState<string | null>(null);
  const [dropTarget, setDropTarget] = useState<{ kind: "app" | "file"; id: string } | null>(null);
  const [dragKind, setDragKind] = useState<"app" | "file" | null>(null);
  const [outDrag, setOutDrag] = useState<null | { appId: string; width: number; height: number; outside: boolean }>(null);
  const outX = useMotionValue(0);
  const outY = useMotionValue(0);
  const motionOff = motionDisabled();
  const outGesture = useRef<null | { pointer: number; x: number; y: number; rect: DOMRect }>(null);
  const outDragRef = useRef<null | { folderId: string; appId: string; closed: boolean }>(null);
  const outCleanup = useRef<null | (() => void)>(null);
  const { flight: dropFlight, play: playDropFlight } = useDropFlight(460);
  const { returningApp, highlightReturningApp } = useAppReturnHighlight(380);
  const size = useGridSize(shortcuts);
  // The shortcut area ends above the dock.
  const { cols, rows: visibleRows } = gridMetrics(size.width, size.height, CELL.width, CELL.height, GAP);
  // Spread the leftover horizontal space between columns so the last column
  // (and a widget placed there) reaches the desktop edge exactly.
  const stepX = cols > 1 ? Math.max(CELL.width + GAP, (size.width - CELL.width) / (cols - 1)) : CELL.width + GAP;
  const gapX = stepX - CELL.width;
  const allCells = desktopCells.use();
  const storedCells = useMemo(() => desktopGridCells(allCells, cols, visibleRows), [allCells, cols, visibleRows]);
  const layoutPrefix = desktopGridPrefix(cols, visibleRows);
  const widgetSpans = useMemo<Record<string, GridSpan>>(
    () => Object.fromEntries(visibleWidgets.map((widget) => [widget.id, storedCells[widget.id]?.span ?? widget.span])),
    [visibleWidgets, storedCells]
  );

  // A drag suppresses the click that follows its release; any *new* pointer
  // gesture (even outside an icon) must clear that flag so the next click is
  // not swallowed.
  useEffect(() => {
    const clear = () => { suppressClick.current = false; };
    window.addEventListener("pointerdown", clear, true);
    return () => {
      window.removeEventListener("pointerdown", clear, true);
      outCleanup.current?.();
    };
  }, []);

  const currentFolder = workspace.effective.folders.find((item) => item.id === folder);
  // Apps filed into an app folder live only inside it (as on the launcher).
  const filedAppIds = useMemo(() => new Set(workspace.effective.folders.flatMap((entry) => entry.apps)), [workspace.effective.folders]);
  const visible = useMemo(() => layout.visibleIds.map(id => byId.get(id))
    .filter((app): app is ShellApp => app !== undefined && !app.desktopHidden && !filedAppIds.has(app.id)),
  [layout.visibleIds, byId, filedAppIds]);
  const hidden = layout.layout.hidden.map((id) => byId.get(id)).filter((app): app is ShellApp => app !== undefined);
  const menuApp = menu?.appId ? byId.get(menu.appId) : undefined;
  const menuFolder = menu?.folderId ? workspace.effective.folders.find((entry) => entry.id === menu.folderId) : undefined;

  const items = useMemo<DesktopItem[]>(() => {
    const list: DesktopItem[] = [];
    for (const entry of workspace.effective.folders) list.push({ id: `folder:${entry.id}`, kind: "folder", folderId: entry.id, name: entry.name });
    for (const app of visible) list.push({ id: app.id, kind: "app", app, name: app.title });
    for (const file of desktopFiles.files) list.push({ id: `file:${file.id}`, kind: "file", name: file.name, file });
    for (const widget of visibleWidgets) list.push({ id: widget.id, kind: "widget", widget, name: widget.title });
    return list;
  }, [workspace.effective.folders, visible, desktopFiles.files, visibleWidgets]);
  const { effective, rows } = useMemo(() => {
    const ids = items.map(item => item.id);
    const widgetSizes = visibleWidgets.map(widget => widgetSpans[widget.id]!);
    const spanRows = widgetSizes.reduce((sum, span) => sum + span.rows, 0);
    const cellCount = ids.length - widgetSizes.length + widgetSizes.reduce(
      (sum, span) => sum + Math.min(cols, span.cols) * span.rows, 0
    );
    const savedBottom = ids.reduce((bottom, id) => {
      const row = storedCells[id]?.row;
      if (row === undefined || !Number.isInteger(row) || row < 0 || row > ids.length + visibleRows + spanRows) return bottom;
      return Math.max(bottom, row + (widgetSpans[id]?.rows ?? 1));
    }, 0);
    let rows = Math.max(visibleRows, savedBottom, Math.ceil(cellCount / cols), ...widgetSizes.map(span => span.rows));
    let effective: Record<string, GridCell> = {};
    let placed = false;
    while (!placed) {
      const preferred: Record<string, GridCell> = {};
      let row = 0;
      for (const widget of visibleWidgets) {
        const span = widgetSpans[widget.id]!;
        preferred[widget.id] = { col: Math.max(0, cols - span.cols), row };
        row += span.rows;
      }
      effective = resolveCells(ids, storedCells, cols, rows, "column", widgetSpans, preferred);
      placed = Object.keys(effective).length === ids.length;
      if (!placed) rows += 1;
    }
    return { effective, rows };
  }, [items, storedCells, cols, visibleRows, visibleWidgets, widgetSpans]);

  const occupiedRows = Object.entries(effective).reduce(
    (bottom, [id, cell]) => Math.max(bottom, cell.row + (widgetSpans[id]?.rows ?? 1)), 0
  );
  const placementRows = Math.max(visibleRows, occupiedRows);

  function saveCells(cells: Record<string, GridCell>, prefix = layoutPrefix) {
    desktopCells.setMany(Object.fromEntries(Object.entries(cells).map(([id, cell]) => [
      prefix + id, { ...cell, ...(widgetSpans[id] ? { span: widgetSpans[id] } : {}) }
    ])));
  }

  // Close the opened folder with Escape.
  useEffect(() => {
    if (!currentFolder) return;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") closeFolderAnimated(); };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [currentFolder]);

  // Position every item with CSSOM: the shell's strict style-src CSP blocks an
  // inline `style` attribute, so positions are set through `element.style`.
  useLayoutEffect(() => {
    const host = grid.current;
    if (!host) return;
    host.style.setProperty("--placement-step-x", `${stepX}px`);
    host.style.setProperty("--placement-step-y", `${STEP_Y}px`);
    host.style.minHeight = `${Math.max(0, occupiedRows * STEP_Y - GAP)}px`;
    for (const element of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
      const id = element.dataset.gridId;
      if (!id) continue;
      const dragging = !!draggingIds?.has(id);
      const settling = element.hasAttribute("data-settling");
      const cell: GridCell | undefined = effective[id];
      const point = { x: (cell?.col ?? 0) * stepX, y: (cell?.row ?? 0) * STEP_Y };
      element.style.position = "absolute";
      element.style.left = `${point.x}px`;
      element.style.top = `${point.y}px`;
      element.style.zIndex = dragging || settling ? "25" : "";
      element.toggleAttribute("data-dragging", dragging);
      if (!dragging && !settling) {
        element.style.removeProperty("transform");
        element.style.removeProperty("--drag-transform");
        element.style.removeProperty("will-change");
      }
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
  }, [items, effective, draggingIds, widgetSpans, cols, rows, occupiedRows, stepX, gapX]);

  function incomingAppForFolder(folderId: string): string | undefined {
    if (dropFlight?.kind === "app" && dropFlight.folderId === folderId) return dropFlight.app?.id;
    if (dropTarget?.kind === "app" && dropTarget.id === folderId && draggingIds && draggingIds.size === 1) {
      const id = Array.from(draggingIds)[0];
      if (id && byId.has(id)) return id;
    }
    return undefined;
  }
  function appFolderPreview(folderId: string, incomingId?: string) {
    const storedApps = workspace.effective.folders.find((entry) => entry.id === folderId)?.apps ?? [];
    const incoming = incomingId && byId.has(incomingId) ? incomingId : undefined;
    const baseApps = incoming ? storedApps.filter((id) => id !== incoming) : storedApps;
    const previewApps = [...baseApps.slice(0, incoming ? 8 : 9), ...(incoming ? [incoming] : [])];
    const transition = motionOff ? { duration: 0 } : {
      layout: { type: "spring" as const, stiffness: 520, damping: 38, mass: 0.55 },
      opacity: { duration: 0.16, ease: FOLDER_EASE },
      scale: { type: "spring" as const, stiffness: 420, damping: 32, mass: 0.6 }
    };
    return <LayoutGroup id={`desktop-folder-${folderId}`}>
      <span className="desktop-icon__art folder-preview" aria-hidden="true">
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

  function fileFolderStack(item: DesktopItem) {
    const file = item.file!;
    const open = Boolean(
      (dropTarget?.kind === "file" && dropTarget.id === file.id) ||
      (dropFlight?.kind !== "app" && dropFlight?.folderId === file.id)
    );
    const transition = motionOff ? { duration: 0 } : { duration: 0.22, ease: FOLDER_EASE };
    return <span className="file-folder-stack">
      <motion.span className="file-folder-layer file-folder-layer--closed" initial={false}
        animate={{ opacity: open ? 0 : 1 }} transition={transition}>
        <FolderArtwork count={file.children} />
      </motion.span>
      <motion.span className="file-folder-layer file-folder-layer--open" initial={false}
        animate={{ opacity: open ? 1 : 0, y: open ? 0 : 4 }} transition={transition}>
        <FolderArtwork count={Math.max(1, Math.min(4, file.children || 1))} />
      </motion.span>
    </span>;
  }

  function openFolderAnimated(folderId: string) {
    const target = desktopFolderAt(folderId);
    if (!target) { setFolder(folderId); return; }
    target.setAttribute("data-folder-vt", "");
    runFolderViewTransition(() => {
      target.removeAttribute("data-folder-vt");
      setFolder(folderId);
    }, () => target.removeAttribute("data-folder-vt"));
  }

  function closeFolderAnimated() {
    if (!folder) return;
    const target = desktopFolderAt(folder);
    runFolderViewTransition(() => {
      target?.setAttribute("data-folder-vt", "");
      setFolder(null);
    }, () => target?.removeAttribute("data-folder-vt"));
  }

  function navigate(app: ShellApp) {
    rememberRecent(app.path);
    open(app.path);
  }

  function openFile(file: DesktopFile) {
    if (file.directory) {
      const username = snapshot?.user?.username || snapshot?.user?.displayName?.toLowerCase() || "user";
      const query = new URLSearchParams({ path: `/user/${username}/${DESKTOP_FOLDER_NAME}/${file.name}` });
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

  function persistFolders(folders: typeof workspace.effective.folders) {
    void workspace.save("device", { ...workspace.effective, folders });
  }
  function newAppFolder() {
    const id = `folder-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`;
    persistFolders([...workspace.effective.folders, { id, name: t("launcher.newFolder"), apps: [] }]);
    setRenamingFolder(id);
  }
  function renameFolder(folderId: string, name: string) {
    const trimmed = name.trim();
    if (trimmed) persistFolders(workspace.effective.folders.map((entry) => entry.id === folderId ? { ...entry, name: trimmed } : entry));
    setRenamingFolder(null);
  }
  function removeFolder(folderId: string) {
    persistFolders(workspace.effective.folders.filter((entry) => entry.id !== folderId));
    if (folder === folderId) setFolder(null);
    if (renamingFolder === folderId) setRenamingFolder(null);
  }
  function fileIntoFolder(folderId: string, appId: string) {
    persistFolders(workspace.effective.folders.map((entry) => {
      const apps = entry.apps.filter((id) => id !== appId);
      return entry.id === folderId ? { ...entry, apps: [...apps, appId] } : { ...entry, apps };
    }));
  }
  function removeFromFolder(folderId: string, appId: string) {
    persistFolders(workspace.effective.folders.map((entry) => entry.id === folderId
      ? { ...entry, apps: entry.apps.filter((id) => id !== appId) }
      : entry));
  }
  function uniqueDesktopName(base: string, extension: string) {
    const names = new Set(desktopFiles.files.map((entry) => entry.name.toLocaleLowerCase()));
    let candidate = `${base}${extension}`;
    for (let index = 2; names.has(candidate.toLocaleLowerCase()); index += 1) candidate = `${base} ${index}${extension}`;
    return candidate;
  }
  async function newDesktopFolder() {
    const ok = await desktopFiles.createFolder(uniqueDesktopName(t("files.newFolder"), ""));
    if (!ok) showToast({ title: t("files.title"), message: t("files.unavailable"), variant: "warning" });
  }
  async function newDesktopFile() {
    const ok = await desktopFiles.createFile(uniqueDesktopName(t("files.newFile"), ".txt"));
    if (!ok) showToast({ title: t("files.title"), message: t("files.unavailable"), variant: "warning" });
  }
  function appFolderUnderPoint(x: number, y: number): string | null {
    const elements = document.elementsFromPoint?.(x, y) ?? (document.elementFromPoint?.(x, y) ? [document.elementFromPoint(x, y)!] : []);
    for (const element of elements) {
      if ((element as Element).closest?.("[data-dragging]")) continue;
      const folder = (element as Element).closest?.<HTMLElement>("[data-folder-id]");
      if (folder?.dataset.folderId) return folder.dataset.folderId;
    }
    return null;
  }
  function desktopGridItem(gridId: string) {
    return Array.from(shortcuts.current?.querySelectorAll<HTMLElement>(".desktop-grid [data-grid-id]") ?? [])
      .find((element) => element.dataset.gridId === gridId) ?? null;
  }
  function desktopFolderAt(folderId: string) {
    return Array.from(shortcuts.current?.querySelectorAll<HTMLElement>(".desktop-grid [data-folder-id]") ?? [])
      .find((element) => element.dataset.folderId === folderId) ?? null;
  }
  function playAppFlight(appId: string, folderId: string, point?: { x: number; y: number }) {
    const app = byId.get(appId);
    if (!app) return;
    const source = rectOf(desktopGridItem(appId)?.querySelector(".desktop-icon__art"));
    const to = rectOf(desktopFolderAt(folderId)?.querySelector(".desktop-icon__art"));
    if (!to) return;
    const size = source?.width ?? 56;
    const from = point ? pointerRect(point.x, point.y, size) : source;
    if (from) playDropFlight({ kind: "app", app, from, to, folderId, sourceId: appId });
  }
  async function moveDesktopEntryIntoFolder(fileId: string, fileName: string, folderId: string) {
    if (!live || fileId === folderId) return;
    try {
      const query = new URLSearchParams({ id: fileId, parent: folderId, name: fileName });
      const response = await live.request(`/api/v1/files?${query}`, { method: "PUT", credentials: "same-origin" });
      if (!response.ok) throw new Error("move");
      window.dispatchEvent(new Event(PERSONAL_FILES_CHANGED));
    } catch {
      showToast({ title: t("files.title"), message: t("files.unavailable"), variant: "warning" });
    }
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
    if (event.button !== 0 || ((event.metaKey || event.ctrlKey || event.shiftKey) && !selected.has(id))) return;
    const group = selected.has(id) ? new Set([...selected].filter(id => effective[id])) : new Set([id]);
    dragStart.current = { id, pointer: event.pointerId, x: event.clientX, y: event.clientY, layout: layoutPrefix, group };
    const capture = (event.target as Element).closest(".workspace-widget") ?? event.currentTarget;
    capture.setPointerCapture?.(event.pointerId);
  }

  function pointerIsOnDesktop(x: number, y: number) {
    const host = shortcuts.current;
    const rect = host?.getBoundingClientRect();
    if (!host || !rect || x < rect.left || y < rect.top || x >= rect.left + host.clientWidth || y >= rect.top + host.clientHeight) return false;
    const target = document.elementFromPoint?.(x, y);
    return !target || host.contains(target);
  }

  function dragOffset(group: ReadonlySet<string>, dx: number, dy: number) {
    let minX = -Infinity, minY = -Infinity, maxX = Infinity, maxY = Infinity;
    for (const id of group) {
      const cell = effective[id];
      if (!cell) continue;
      const span = widgetSpans[id] ?? { cols: 1, rows: 1 };
      minX = Math.max(minX, -cell.col * stepX);
      minY = Math.max(minY, -cell.row * STEP_Y);
      maxX = Math.min(maxX, (cols - cell.col - Math.min(cols, span.cols)) * stepX);
      maxY = Math.min(maxY, (placementRows - cell.row - span.rows) * STEP_Y);
    }
    return { dx: Math.max(minX, Math.min(dx, maxX)), dy: Math.max(minY, Math.min(dy, maxY)) };
  }

  function movePointer(event: PointerEvent<HTMLDivElement>) {
    const start = dragStart.current;
    if (!start || start.pointer !== event.pointerId) { move(event); return; }
    if (start.layout !== layoutPrefix) { endPointer(event); return; }
    const dx = event.clientX - start.x, dy = event.clientY - start.y;
    if (!suppressClick.current && Math.abs(dx) + Math.abs(dy) < 6) return;
    suppressClick.current = true;
    const offset = dragOffset(start.group, dx, dy);
    dragOffsetNow.current = offset;
    if (dragElements.current.size === 0) {
      const elements = new Map<string, HTMLElement>();
      const host = grid.current;
      if (host) {
        for (const element of host.querySelectorAll<HTMLElement>("[data-grid-id]")) {
          const id = element.dataset.gridId;
          if (id && start.group.has(id)) elements.set(id, element);
        }
      }
      dragElements.current = elements;
      setSelected(new Set(start.group));
      setDraggingIds(new Set(start.group));
    }
    for (const element of dragElements.current.values()) {
      element.toggleAttribute("data-dragging", true);
      element.style.willChange = "transform";
      element.style.setProperty("--drag-transform", `translate3d(${offset.dx}px, ${offset.dy}px, 0)`);
    }
    if (start.group.size === 1 && byId.has(start.id)) {
      setDragKind("app");
      const folderId = appFolderUnderPoint(event.clientX, event.clientY);
      setDropTarget((current) => {
        if (!folderId) return current ? null : current;
        return current?.kind === "app" && current.id === folderId ? current : { kind: "app", id: folderId };
      });
    } else {
      setDragKind((current) => current === null ? current : null);
      setDropTarget((current) => current === null ? current : null);
    }
  }

  function settleDraggedElements(dx: number, dy: number) {
    for (const element of dragElements.current.values()) {
      element.setAttribute("data-settling", "");
      element.style.setProperty("--drag-transform", `translate3d(${dx}px, ${dy}px, 0)`);
      const finish = () => {
        element.removeAttribute("data-settling");
        element.style.removeProperty("--drag-transform");
        element.style.removeProperty("will-change");
      };
      requestAnimationFrame(() => {
        requestAnimationFrame(() => element.style.setProperty("--drag-transform", "translate3d(0px, 0px, 0px)"));
      });
      window.setTimeout(finish, 280);
    }
  }

  function endPointer(event: PointerEvent<HTMLDivElement>) {
    end();
    const start = dragStart.current;
    if (!start || start.pointer !== event.pointerId) {
      setDropTarget(null);
      setDragKind(null);
      setDraggingIds(null);
      dragElements.current = new Map();
      return;
    }
    dragStart.current = null;
    const origin = effective[start.id];
    const onDesktop = pointerIsOnDesktop(event.clientX, event.clientY);
    const folderId = start.group.size === 1 && byId.has(start.id) ? appFolderUnderPoint(event.clientX, event.clientY) : null;
    const cancelled = event.type !== "pointerup" || !origin || start.layout !== layoutPrefix || !suppressClick.current || !onDesktop;
    if (folderId && !cancelled) {
      playAppFlight(start.id, folderId);
      setDraggingIds(null);
      setDropTarget(null);
      setDragKind(null);
      dragElements.current = new Map();
      fileIntoFolder(folderId, start.id);
      setSelected(new Set());
      return;
    }
    if (!cancelled) {
      const { dx, dy } = dragOffsetNow.current;
      const colDelta = Math.round(dx / stepX);
      const rowDelta = Math.round(dy / STEP_Y);
      settleDraggedElements(dx - colDelta * stepX, dy - rowDelta * STEP_Y);
      const target = { col: origin.col + colDelta, row: origin.row + rowDelta };
      const next = moveCells(effective, start.group, start.id, target, cols, rows, 0, widgetSpans);
      if (next !== effective) saveCells(next);
    } else if (dragElements.current.size > 0) {
      settleDraggedElements(dragOffsetNow.current.dx, dragOffsetNow.current.dy);
    }
    setDraggingIds(null);
    setDropTarget(null);
    setDragKind(null);
    dragElements.current = new Map();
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

  async function dropOnDesktop(event: DragEvent) {
    const transfer = event.dataTransfer;
    if (!hasOsDrag(transfer) && !Array.from(transfer.types).includes("Files")) return;
    event.preventDefault();
    const item = readOsDrag(transfer);
    const rect = grid.current?.getBoundingClientRect();
    if (!rect || !pointerIsOnDesktop(event.clientX, event.clientY)) return;
    const cell = {
      col: Math.max(0, Math.min(cols - 1, Math.floor((event.clientX - rect.left) / stepX))),
      row: Math.max(0, Math.min(placementRows - 1, Math.floor((event.clientY - rect.top) / STEP_Y)))
    };
    if (item?.kind === "app") {
      const app = byId.get(item.id);
      if (!app) return;
      if (app.subapp && owner) pinRuntimeSubapp(owner, app.subapp.parent, app.subapp.id, true);
      const folders = workspace.effective.folders;
      const wasFiled = folders.some(folder => folder.apps.includes(item.id));
      if (wasFiled || layout.layout.hidden.includes(item.id)) {
        const saved = await workspace.save("device", {
          ...workspace.effective,
          folders: folders.map(folder => ({ ...folder, apps: folder.apps.filter(id => id !== item.id) })),
          desktop: { ...layout.layout, hidden: layout.layout.hidden.filter(id => id !== item.id) }
        });
        if (!saved) return;
      }
    } else if (item?.kind === "file") {
      if (!desktopFiles.files.some(file => file.id === item.id)) {
        try {
          const parent = await ensureDesktopFolder(live?.request);
          if (!parent || !live) throw new Error("unavailable");
          const params = new URLSearchParams({ id: item.id, parent, name: item.name });
          const response = await live.request(`/api/v1/files?${params}`, { method: "PUT", credentials: "same-origin" });
          if (!response.ok) throw new Error("move");
          window.dispatchEvent(new Event(PERSONAL_FILES_CHANGED));
        } catch {
          showToast({ title: t("files.title"), message: t("files.unavailable"), variant: "warning" });
          return;
        }
      }
    } else {
      for (const file of Array.from(transfer.files)) await desktopFiles.upload(file);
      return;
    }
    const id = item.kind === "file" ? `file:${item.id}` : item.id;
    if (effective[id]) {
      const group = selected.has(id) ? selected : new Set([id]);
      const origin = effective[id]!;
      const { dx, dy } = dragOffset(group, (cell.col - origin.col) * stepX, (cell.row - origin.row) * STEP_Y);
      saveCells(moveCells(effective, group, id, { col: origin.col + dx / stepX, row: origin.row + dy / STEP_Y }, cols, rows, 0, widgetSpans));
    } else {
      saveCells({ ...effective, [id]: cell });
    }
  }

  function beginOutDrag(folderId: string, appId: string, event: PointerEvent<HTMLElement>) {
    if (event.button !== 0) return;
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
    const target = outDragRef.current;
    if (!entry || !target || entry.pointer !== event.pointerId) return;
    if (Math.hypot(event.clientX - entry.x, event.clientY - entry.y) <= 6) return;
    suppressClick.current = true;
    const x = entry.rect.left + event.clientX - entry.x;
    const y = entry.rect.top + event.clientY - entry.y;
    outX.set(x);
    outY.set(y);
    const outside = !document.elementFromPoint?.(event.clientX, event.clientY)?.closest(".launcher-folder");
    if (outside && !target.closed) {
      // Reveal the desktop as soon as the pointer leaves the folder card so the
      // user can see the actual drop target while still dragging the app.
      target.closed = true;
      setFolder(null);
    }
    setOutDrag((current) => {
      if (!current) return { appId: target.appId, width: entry.rect.width, height: entry.rect.height, outside };
      return current.outside === outside ? current : { ...current, outside };
    });
  }
  function endOutDrag(event: { pointerId: number; clientX: number; clientY: number }) {
    const entry = outGesture.current;
    const target = outDragRef.current;
    if (!entry || !target || entry.pointer !== event.pointerId) return;
    const dx = event.clientX - entry.x, dy = event.clientY - entry.y;
    outGesture.current = null;
    outDragRef.current = null;
    const inside = !target.closed && document.elementFromPoint?.(event.clientX, event.clientY)?.closest(".launcher-folder");
    if (Math.abs(dx) + Math.abs(dy) > 6 && !inside) {
      suppressClick.current = true;
      const rect = grid.current?.getBoundingClientRect();
      const col = Math.max(0, Math.min(Math.max(0, cols - 1), Math.floor((event.clientX - (rect?.left ?? 0)) / stepX)));
      const row = Math.max(0, Math.min(Math.max(0, placementRows - 1), Math.floor((event.clientY - (rect?.top ?? 0)) / STEP_Y)));
      saveCells({ [target.appId]: { col, row } });
      removeFromFolder(target.folderId, target.appId);
      setFolder(null);
      setSelected(new Set());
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

  function moveMenuEntryToFolder(folderId: string) {
    if (menu?.file) {
      void moveDesktopEntryIntoFolder(menu.file.id, menu.file.name, folderId);
      return;
    }
    if (menuApp) {
      fileIntoFolder(folderId, menuApp.id);
      setSelected(new Set());
    }
  }

  const moveTargets = menu?.file
    ? desktopFiles.files.filter((entry) => entry.directory && entry.id !== menu.file!.id).map((entry) => ({ id: entry.id, name: entry.name }))
    : menuApp
      ? workspace.effective.folders.filter((entry) => entry.id !== menu?.folderId).map((entry) => ({ id: entry.id, name: entry.name }))
      : [];

  return <main className={`desktop-home${currentFolder ? " is-folder-open" : ""}`} aria-label={t("desktop.label")} onContextMenu={openShortcutsMenu}
    onPointerDown={begin} onPointerMove={movePointer} onPointerUp={endPointer} onPointerCancel={endPointer}
    onLostPointerCapture={event => { if (event.target === event.currentTarget) end(); }}
    onDragOver={event => {
      if (!hasOsDrag(event.dataTransfer) && !Array.from(event.dataTransfer.types).includes("Files")) return;
      event.preventDefault();
      if (dropTarget?.kind === "file" && !(event.target as Element).closest?.("[data-file-folder-id]")) {
        setDropTarget(null);
      }
      if (!pointerIsOnDesktop(event.clientX, event.clientY)) {
        event.dataTransfer.dropEffect = "none";
      } else {
        event.dataTransfer.dropEffect = event.dataTransfer.effectAllowed === "copyMove" ? "move" : "copy";
      }
    }}
    onDrop={event => void dropOnDesktop(event)}>
    <div ref={shortcuts} className="desktop-shortcuts"
      onKeyDown={event => { if (event.key === "Escape") setSelected(new Set()); }}>
      <div ref={grid} className="desktop-grid" data-placing={!!draggingIds || undefined} data-folder-target={dropTarget ? "" : undefined} role="group" aria-label={t("desktop.shortcuts")}>
        {items.map((item) => item.kind === "folder"
          ? renamingFolder === item.folderId
            ? <div key={item.id} className={`desktop-icon desktop-app is-renaming${selected.has(item.id) ? " is-selected" : ""}`} data-grid-id={item.id}>
                {appFolderPreview(item.folderId!, incomingAppForFolder(item.folderId!))}
                <input className="desktop-rename" autoFocus defaultValue={item.name} maxLength={128}
                  onPointerDown={event => event.stopPropagation()} onClick={event => event.stopPropagation()}
                  onBlur={event => renameFolder(item.folderId!, event.target.value)}
                  onKeyDown={event => {
                    if (event.key === "Enter") event.currentTarget.blur();
                    if (event.key === "Escape") setRenamingFolder(null);
                  }} />
              </div>
            : <button key={item.id} type="button" className={`desktop-icon desktop-app${selected.has(item.id) ? " is-selected" : ""}${dropTarget?.kind === "app" && dropTarget.id === item.folderId ? " is-drop-target" : ""}${dropFlight?.kind === "app" && dropFlight.folderId === item.folderId ? " is-absorbing" : ""}`} data-grid-id={item.id}
                data-folder-id={item.folderId}
                data-drop-candidate={dragKind === "app" ? "" : undefined}
                data-drop-label={dropTarget?.kind === "app" && dropTarget.id === item.folderId ? t("desktop.dropHere") : undefined}
                aria-pressed={selected.has(item.id)} onPointerDown={event => beginFreeDrag(item.id, event)} onDragStart={event => event.preventDefault()}
                onClick={event => { if (selectItem(item.id, event)) openFolderAnimated(item.folderId!); }}
                onContextMenu={event => {
                  event.preventDefault();
                  event.stopPropagation();
                  if (!selected.has(item.id)) setSelected(new Set([item.id]));
                  setMenu({ x: event.clientX, y: event.clientY, folderId: item.folderId! });
                }}>
              {appFolderPreview(item.folderId!, incomingAppForFolder(item.folderId!))}
              <TruncatedName className="desktop-icon__label" data-adaptive-text="" text={item.name} />
            </button>
          : item.kind === "file"
          ? <button key={item.id} type="button" className={`desktop-icon desktop-app${selected.has(item.id) ? " is-selected" : ""}${dropFlight && dropFlight.kind !== "app" && dropFlight.sourceId === item.file!.id ? " is-filing" : ""}${item.file!.directory && dropTarget?.kind === "file" && dropTarget.id === item.file!.id ? " is-drop-target" : ""}${item.file!.directory && dropFlight?.kind !== "app" && dropFlight?.folderId === item.file!.id ? " is-opening" : ""}`} data-grid-id={item.id}
              data-file-folder-id={item.file!.directory ? item.file!.id : undefined}
              data-drop-candidate={item.file!.directory && dragKind === "file" ? "" : undefined}
              data-drop-label={item.file!.directory && dropTarget?.kind === "file" && dropTarget.id === item.file!.id ? t("desktop.dropHere") : undefined}
              aria-pressed={selected.has(item.id)} draggable={!(selected.has(item.id) && selected.size > 1)}
              onPointerDown={event => {
                touch.current = event.pointerType === "touch";
                if (touch.current || (selected.has(item.id) && selected.size > 1)) beginFreeDrag(item.id, event);
              }} onDragStart={event => {
                const file = item.file!;
                setDropTarget(null);
                setDragKind("file");
                writeOsDrag(event.dataTransfer, { kind: "file", id: file.id, name: file.name, directory: file.directory });
                suppressClick.current = true;
              }}
              onDragEnd={() => { setDropTarget(null); setDragKind(null); }}
              onDragOver={event => {
                if (!item.file!.directory || !hasOsFileDrag(event.dataTransfer)) return;
                event.preventDefault();
                event.stopPropagation();
                event.dataTransfer.dropEffect = "move";
                setDropTarget((current) => current?.kind === "file" && current.id === item.file!.id ? current : { kind: "file", id: item.file!.id });
              }}
              onDragLeave={event => {
                if (!item.file!.directory || event.currentTarget.contains(event.relatedTarget as Node | null)) return;
                setDropTarget((current) => current?.kind === "file" && current.id === item.file!.id ? null : current);
              }}
              onDrop={event => {
                if (!item.file!.directory) return;
                const drag = readOsDrag(event.dataTransfer);
                if (drag?.kind !== "file") return;
                event.preventDefault();
                event.stopPropagation();
                setDropTarget(null);
                setDragKind(null);
                if (drag.id !== item.file!.id) {
                  const source = rectOf(desktopGridItem(`file:${drag.id}`)?.querySelector(".desktop-icon__art"));
                  const to = rectOf(event.currentTarget.querySelector(".desktop-icon__art"));
                  const size = source?.width ?? 56;
                  if (to) playDropFlight({
                    kind: drag.directory ? "directory" : "file", from: pointerRect(event.clientX, event.clientY, size), to,
                    fileName: drag.name, folderId: item.file!.id, sourceId: drag.id
                  });
                  void moveDesktopEntryIntoFolder(drag.id, drag.name, item.file!.id);
                }
              }}
              onClick={event => { if (selectItem(item.id, event) && event.detail < 2) openFile(item.file!); }}
              onDoubleClick={event => { if (!suppressClick.current && !touch.current && !event.ctrlKey && !event.metaKey && !event.shiftKey) openFile(item.file!); }}
              onContextMenu={event => {
                event.preventDefault();
                event.stopPropagation();
                if (!selected.has(item.id)) setSelected(new Set([item.id]));
                setMenu({ x: event.clientX, y: event.clientY, file: item.file! });
              }}>
              <span className={`desktop-icon__art is-file${item.file!.directory ? " is-directory" : ""}`} aria-hidden="true">
                {item.file!.directory ? fileFolderStack(item) : <FileArtwork className="desktop-file-art" name={item.file!.name} />}
              </span>
              <TruncatedName className="desktop-icon__label" data-adaptive-text="" text={item.name} />
            </button>
          : item.kind === "widget"
          ? <div key={item.id} data-grid-id={item.id} className={`desktop-widget-slot${selected.has(item.id) ? " is-selected" : ""}`}
              onPointerDown={event => {
                if (!(event.target as Element).closest("button, a, input, select, textarea")) beginFreeDrag(item.id, event);
              }}
              onDragStart={event => event.preventDefault()}>
              <ResizableWidget widget={item.widget!} cell={effective[item.id]} span={widgetSpans[item.id]!}
                cells={effective} spans={widgetSpans} cols={cols} rows={rows}
                stepX={stepX} stepY={STEP_Y} gap={gapX}
                onActivate={() => { dragStart.current = null; dragElements.current = new Map(); setDraggingIds(null); setMenu(null); }}
                onResize={span => {
                  saveCells(effective);
                  desktopCells.setSpan(layoutPrefix + item.id, span);
                }} />
            </div>
          : (() => {
            const installing = item.app!.installing === true;
            const justCompleted = !installing && completedAppId === item.app!.id;
            return <ShellLink
              key={item.id}
              to={item.app!.path}
              className={`desktop-icon desktop-app${installing ? " is-installing" : ""}${justCompleted ? " is-install-complete" : ""}${selected.has(item.id) ? " is-selected" : ""}${returningApp === item.id ? " is-returning" : ""}${dropFlight?.kind === "app" && dropFlight.sourceId === item.id ? " is-filing" : ""}`}
              data-grid-id={item.id}
              data-app-id={item.id}
              aria-current={selected.has(item.id) ? "true" : undefined}
              draggable={false}
              onClick={event => { if (installing || !selectItem(item.id, event)) return; rememberRecent(item.app!.path); }}
              onKeyDown={(event) => onIconKeyDown(item.app!, event)}
              onPointerDown={(event) => { if (!installing) beginFreeDrag(item.id, event); }}
              onDragStart={(event) => event.preventDefault()}
              onContextMenu={(event) => { event.preventDefault(); event.stopPropagation(); if (installing) return; if (!selected.has(item.id)) setSelected(new Set([item.id])); setMenu({ x: event.clientX, y: event.clientY, appId: item.id }); }}
            >
              <span className={`desktop-icon__art${item.app!.system ? " is-system" : ""}${installing ? " is-installing" : ""}${justCompleted ? " is-install-complete" : ""}`} aria-hidden={installing ? undefined : "true"}>
                <AppIcon app={item.app!} />
                {installing ? <AppInstallProgress stage={item.app!.installStage} action={item.app!.installAction} detail={item.app!.installDetail} /> : null}
                {justCompleted ? <AppInstallCompleteBadge /> : null}
                {!installing && statusIndicators ? <i className={`desktop-icon__status desktop-icon__status--${statusFor(item.app!)}`} /> : null}
              </span>
              {installing
                ? <span className="desktop-icon__label desktop-icon__label--installing" role="status">
                    <TruncatedName className="desktop-icon__install-name" data-adaptive-text="" text={item.app!.title} />
                    <span className="desktop-icon__install-status">{operationStatusLabel(t, item.app!.installStage ?? "queued", item.app!.installAction)}</span>
                  </span>
                : <TruncatedName className="desktop-icon__label" data-adaptive-text="" text={item.app!.title} />}
            </ShellLink>;
          })())}
      </div>
    </div>
    {marquee}
    <input ref={uploadInput} type="file" multiple hidden onChange={event => {
      const files = Array.from(event.target.files ?? []);
      event.target.value = "";
      void (async () => {
        for (const file of files) {
          if (!await desktopFiles.upload(file)) {
            showToast({ title: t("files.title"), message: t("files.unavailable"), variant: "warning" });
            break;
          }
        }
      })();
    }} />
    <DesktopContextMenu
      menu={menu}
      app={menuApp}
      appStatus={menuApp ? statusFor(menuApp) : undefined}
      folderName={menuFolder?.name}
      onOpenFile={openFile}
      appSettingsPath={menuApp?.managePath ?? menuApp?.settingsPath}
      hidden={hidden}
      widgets={layout.layout.widgets}
      onClose={() => setMenu(null)}
      onOpen={(id) => { const app = byId.get(id); if (app) navigate(app); }}
      onStartApp={menuApp ? () => void runtimeAction(menuApp, "start") : undefined}
      onStopApp={menuApp ? () => void runtimeAction(menuApp, "stop") : undefined}
      onRestartApp={menuApp ? () => void runtimeAction(menuApp, "restart") : undefined}
      onRemoveFromFolder={menuApp && menu?.folderId ? () => removeFromFolder(menu.folderId!, menuApp.id) : undefined}
      moveTargets={moveTargets}
      onMoveToFolder={moveMenuEntryToFolder}
      onOpenAppSettings={(path) => open(path)}
      onRemove={(id) => { layout.hide(id); setSelected(new Set()); }}
      onOpenFolder={(id) => openFolderAnimated(id)}
      onRenameFolder={(id) => setRenamingFolder(id)}
      onRemoveFolder={removeFolder}
      onNewAppFolder={newAppFolder}
      onNewFolder={() => void newDesktopFolder()}
      onNewFile={() => void newDesktopFile()}
      onUploadFile={() => uploadInput.current?.click()}
      onRestoreApp={layout.restore}
      onSave={saveArrangement}
      onRestoreLayout={workspace.requestRestore}
      onShowDesktop={() => { dispatch({ type: "minimize-all" }); open("/"); }}
      onResetLayout={() => { desktopCells.clear(); layout.reset(); }}
      onToggleWidgets={layout.toggleWidgets}
      onOpenSettings={() => open("/settings")}
    />
    {currentFolder ? createPortal(
      <div className={`launcher-folder-overlay${outDrag?.outside ? " is-out-dragging" : ""}`} role="dialog" aria-label={currentFolder.name}
        onContextMenu={(event) => event.preventDefault()}
        onClick={(event) => { if (event.target === event.currentTarget) closeFolderAnimated(); }}>
        <div className="launcher-folder">
          <header className="launcher-folder__header">
            <h2>{currentFolder.name}</h2>
            <div className="launcher-folder__actions">
              <button type="button" aria-label={t("workspace.back")} onClick={() => closeFolderAnimated()}>×</button>
            </div>
          </header>
          <div className="app-grid">
            {currentFolder.apps.map((id) => { const app = byId.get(id); return app ? <div key={id}
              onContextMenu={(event) => {
                event.preventDefault();
                event.stopPropagation();
                setMenu({ x: event.clientX, y: event.clientY, appId: id, folderId: currentFolder.id });
              }}
              onPointerDown={(event) => beginOutDrag(currentFolder.id, id, event)}
              onDragStart={(event) => event.preventDefault()}
              onClickCapture={(event) => {
                if (suppressClick.current) {
                  event.preventDefault();
                  event.stopPropagation();
                  suppressClick.current = false;
                }
              }}>
              <AppTile app={app} {...(statusIndicators ? { status: statusFor(app) } : {})} />
            </div> : null; })}
          </div>
          {currentFolder.apps.length === 0 ? <p role="status" className="launcher-empty">{t("launcher.folderEmpty")}</p> : null}
        </div>
      </div>, document.body) : null}
    {outDrag ? createPortal(
      <motion.div className={`springboard-float launcher-folder-drag${outDrag.outside ? " is-over-desktop" : ""}`}
        style={{ x: outX, y: outY, width: outDrag.width, height: outDrag.height }} aria-hidden="true">
        {byId.get(outDrag.appId) ? <AppTile app={byId.get(outDrag.appId)!} minimal {...(statusIndicators ? { status: statusFor(byId.get(outDrag.appId)!) } : {})} /> : null}
      </motion.div>, document.body) : null}
    {outDrag?.outside ? createPortal(
      <p className="launcher-folder__drop-hint" role="status">{t("desktop.dropOnDesktop")}</p>, document.body
    ) : null}
    <DropFlightGhost flight={dropFlight} />
  </main>;
}
