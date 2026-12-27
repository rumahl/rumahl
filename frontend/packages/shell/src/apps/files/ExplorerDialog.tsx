import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { RumahlTextArea } from "@rumahl/ui/components";
import { Button } from "../../components/Button";
import { useI18n } from "../../i18n";
import { browserProfile } from "../../preferences/storage";
import { useShell } from "../../shell/ShellContext";
import { useWindowId } from "../../routing/window-location";
import { parseRumahlPath, resolveRumahlPath, userHomePath } from "../fsClient";
import { FileGrid, FileList, type ViewProps } from "./FileViews";
import { FilesSkeleton } from "./FilesSkeleton";
import { ChevronRightIcon, FilterIcon, FolderIcon, UploadIcon } from "./icons";
import { PathBar, type PathCrumb, type PathOption } from "./PathBar";
import { Sidebar } from "./Sidebar";
import { Toolbar } from "./Toolbar";
import { Topbar } from "./Topbar";
import { useFileDrop } from "./useFileDrop";
import { ROOT, type Item, type StoreCrumb } from "./types";
import { useExplorer } from "./useExplorer";
import "./files.css";
import "./explorer-dialog.css";

/** Program-provided filter; an empty extension list accepts every file. */
export interface PickerFilter {
  /** Localized label shown in the picker footer. */
  label: string;
  /** Accepted file extensions, with or without a leading dot. */
  extensions?: readonly string[];
  /** Value for the upload input's accept attribute; derived when omitted. */
  accept?: string;
}

type PickerProps = {
  title: string;
  application: string;
  onClose: () => void;
  busy?: boolean;
  error?: string | undefined;
  description?: string;
  /** Automatically applied filter supplied by the calling program. */
  filter?: PickerFilter;
  /** Open mode only: also allow returning a folder through onOpen. */
  allowFolders?: boolean;
} & (
  | { mode: "open"; onOpen: (item: Item) => void; pictureUpload?: (file: File, upload: () => Promise<boolean>) => void; allowVideo?: boolean }
  | { mode: "save"; defaultName: string; onSave: (parent: string, name: string) => void }
  | { mode: "folder"; exclude?: string; onChoose: (folder: StoreCrumb) => void }
  | { mode: "grant"; description: string; children: ReactNode; disabled: boolean; onGrant: (files: Item[]) => void }
);

const PAGE_SIZE = 200;
const MAX_PICKS = 16;
const pictureName = /\.(png|jpe?g|webp)$/i;
const wallpaperMediaName = /\.(png|jpe?g|webp|mp4|m4v|webm|mov|ogv)$/i;
export const PICKER_PICTURE_EXTENSIONS = ["png", "jpg", "jpeg", "webp"] as const;
export const PICKER_MEDIA_EXTENSIONS = [...PICKER_PICTURE_EXTENSIONS, "mp4", "m4v", "webm", "mov", "ogv"] as const;

function normalizeExtensions(extensions: readonly string[] | undefined): string[] {
  return [...new Set((extensions ?? [])
    .map((extension) => extension.trim().toLowerCase().replace(/^\*\.?/, "").replace(/^\.+/, ""))
    .filter(Boolean))];
}

function parseFilterExtensions(value: string): string[] {
  const result: string[] = [];
  for (const token of value.split(/[\s,;]+/)) {
    const extension = token.trim().toLowerCase().replace(/^\*\.?/, "").replace(/^\.+/, "");
    if (extension && /^[a-z0-9][a-z0-9._+-]*$/.test(extension) && !result.includes(extension)) {
      result.push(extension);
    }
  }
  return result;
}

function filterTypeSummary(t: ReturnType<typeof useI18n>["t"], extensions: readonly string[], preferred?: string): string {
  if (extensions.length === 0) return t("files.filter.all");
  if (preferred && preferred.length <= 44 && !preferred.includes(",")) return preferred;
  if (extensions.length <= 4) return extensions.map((extension) => `.${extension}`).join(", ");
  return t("files.filter.manyTypes", { count: extensions.length });
}

type WindowRect = { x: number; y: number; width: number; height: number };
type ResizeMode = "move" | "n" | "s" | "e" | "w" | "ne" | "nw" | "se" | "sw";
const WINDOW_MARGIN = 12;
const MIN_WINDOW_WIDTH = 760;
const MIN_WINDOW_HEIGHT = 420;
const DEFAULT_WINDOW_WIDTH = 1040;
const DEFAULT_WINDOW_HEIGHT = 640;

function clampValue(value: number, min: number, max: number) {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

function initialWindowRect(dialog: HTMLDialogElement | null, ownerWindow?: HTMLElement | null): WindowRect {
  const viewportWidth = typeof window === "undefined" ? 1440 : window.innerWidth;
  const viewportHeight = typeof window === "undefined" ? 900 : window.innerHeight;
  const maxWidth = Math.max(1, viewportWidth - WINDOW_MARGIN * 2);
  const maxHeight = Math.max(1, viewportHeight - WINDOW_MARGIN * 2);
  const width = Math.min(DEFAULT_WINDOW_WIDTH, maxWidth);
  const height = Math.min(DEFAULT_WINDOW_HEIGHT, maxHeight);
  const owner = ownerWindow ?? dialog?.closest<HTMLElement>(".shell-window");
  let centerX = viewportWidth / 2;
  let centerY = viewportHeight / 2;
  if (owner) {
    const bounds = owner.getBoundingClientRect();
    centerX = bounds.left + bounds.width / 2;
    centerY = bounds.top + bounds.height / 2;
  }
  const x = clampValue(centerX - width / 2, WINDOW_MARGIN, viewportWidth - width - WINDOW_MARGIN);
  const y = clampValue(centerY - height / 2, WINDOW_MARGIN, viewportHeight - height - WINDOW_MARGIN);
  return { x, y, width, height };
}

/** Personal files only. Navigation and file views are shared with Files, but
 * the caller owns the final action. Opening an entry never grants app access. */
export function ExplorerDialog(props: PickerProps) {
  const { t } = useI18n();
  const shellContext = useShell();
  const { live, snapshot } = shellContext;
  const ownerWindowId = useWindowId();
  const username = snapshot?.user?.username || snapshot?.user?.displayName?.toLowerCase() || "user";
  const [view, setView] = useState<"grid" | "list">("list");
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState("");
  const [name, setName] = useState(props.mode === "save" ? props.defaultName : "");
  const [selection, setSelection] = useState<ReadonlySet<string>>(new Set());
  const [shortcuts, setShortcuts] = useState<Item[]>([]);
  const [compact, setCompact] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const dialogAnchor = useRef<HTMLSpanElement>(null);
  const titleId = useId();
  const descriptionId = useId();
  const [windowRect, setWindowRect] = useState<WindowRect>(() => initialWindowRect(null));
  const [portalHost, setPortalHost] = useState<HTMLElement | null>(null);
  const windowRectRef = useRef(windowRect);
  const interactionCleanup = useRef<(() => void) | null>(null);
  const surface = useRef<HTMLDivElement>(null);
  const focusAfterNavigation = useRef(false);
  const explorer = useExplorer(live?.request ?? null, "", false, { page, pageSize: PAGE_SIZE, strictPage: true, search });
  const { nav, entries, loading, error, storeParent } = explorer;
  const foldersOnly = props.mode === "folder";
  const pictureUpload = props.mode === "open" ? props.pictureUpload : undefined;
  const allowVideo = props.mode === "open" && props.allowVideo === true;
  const programFilter: PickerFilter = foldersOnly
    ? { label: t("files.filter.folders"), extensions: [] }
    : props.filter ?? (pictureUpload
      ? {
          label: t(allowVideo ? "files.filter.media" : "files.filter.images"),
          extensions: allowVideo ? PICKER_MEDIA_EXTENSIONS : PICKER_PICTURE_EXTENSIONS
        }
      : { label: t("files.filter.all"), extensions: [] });
  const baseFilterExtensions = normalizeExtensions(programFilter.extensions);
  const [filterEnabled, setFilterEnabled] = useState(baseFilterExtensions.length > 0);
  const [filterApplied, setFilterApplied] = useState<string[]>(baseFilterExtensions);
  const [filterDraft, setFilterDraft] = useState(baseFilterExtensions.join(", "));
  const [filterOpen, setFilterOpen] = useState(false);
  const filterControl = useRef<HTMLDivElement>(null);
  const parsedFilterDraft = parseFilterExtensions(filterDraft);
  const filterActive = filterEnabled && filterApplied.length > 0;
  const filterExtensions = filterActive ? filterApplied : [];
  const baseFilterActive = filterActive && filterExtensions.join(",") === baseFilterExtensions.join(",");
  const filterDisplayLabel = !filterActive
    ? t("files.filter.all")
    : filterTypeSummary(t, filterExtensions, baseFilterActive ? programFilter.label : undefined);
  const matchesFilter = (name: string) => filterExtensions.length === 0 ||
    filterExtensions.some((extension) => name.toLowerCase().endsWith(`.${extension}`));
  const allowFolders = props.mode === "open" && props.allowFolders === true;
  const uploadAccept = baseFilterActive
    ? programFilter.accept ?? (pictureUpload
      ? (allowVideo ? "image/png,image/jpeg,image/webp,video/mp4,video/webm,video/quicktime,video/ogg" : "image/png,image/jpeg,image/webp")
      : filterExtensions.length ? filterExtensions.map((extension) => `.${extension}`).join(",") : undefined)
    : filterActive ? filterExtensions.map((extension) => `.${extension}`).join(",") : undefined;
  const mediaName = (name: string) => allowVideo ? wallpaperMediaName.test(name) : pictureName.test(name);
  const uploadInput = useRef<HTMLInputElement>(null);
  const [invalidUpload, setInvalidUpload] = useState(false);
  const uploadEnabled = props.mode === "open" && !!live && !props.busy && !loading && !explorer.busy;
  function upload(files: File[]) {
    const file = files[0];
    if (!file || !uploadEnabled) return;
    explorer.clearError();
    setInvalidUpload(false);
    if (pictureUpload) {
      if (files.length !== 1 || !mediaName(file.name) || !matchesFilter(file.name)) { setInvalidUpload(true); return; }
      pictureUpload(file, () => explorer.upload(file));
    } else if (!matchesFilter(file.name)) {
      setInvalidUpload(true);
      return;
    } else {
      void explorer.uploadMany(files);
    }
  }
  const drop = useFileDrop(uploadEnabled, upload, !!pictureUpload);
  const multiple = props.mode === "grant";
  const exclude = props.mode === "folder" ? props.exclude : undefined;
  const items = foldersOnly ? entries.filter(item => item.directory && item.key !== exclude)
    : entries.filter(item => item.directory || matchesFilter(item.name));
  const picked = items.filter(item => selection.has(item.key));
  const first = picked[0];
  const current = nav.trail.at(-1) ?? ROOT;
  const folder = first?.directory ? { id: first.key, name: first.name } : current;
  const pages = Math.ceil(explorer.total / PAGE_SIZE);
  const unavailable = !live || loading || !!error || explorer.busy || props.busy;
  const invalidName = !name.trim() || [".", ".."].includes(name.trim()) || /[/\\]/.test(name) ||
    [...name].some(char => char.charCodeAt(0) < 32);
  const enterFolder = first?.directory && !foldersOnly;
  const disabled = unavailable || (props.mode === "grant" ? !picked.length || picked.length > MAX_PICKS || picked.some(item => item.directory) || props.disabled
    : props.mode === "save" ? !enterFolder && invalidName
    : props.mode === "folder" ? folder.id === exclude : !first);
  const noMatchingFiles = !foldersOnly && filterActive && items.length === 0 && entries.some(item => !item.directory);
  const showFolderAction = allowFolders;

  const busy = props.busy || explorer.busy;
  useEffect(() => {
    if (!filterOpen) return;
    const close = (event: PointerEvent) => {
      if (!filterControl.current?.contains(event.target as Node)) setFilterOpen(false);
    };
    window.addEventListener("pointerdown", close, true);
    return () => window.removeEventListener("pointerdown", close, true);
  }, [filterOpen]);

  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const openDialogs = Array.from(document.querySelectorAll<HTMLDialogElement>("dialog[open]"));
      if (openDialogs.length > 0 && openDialogs[openDialogs.length - 1] !== element) return;
      if (filterOpen) {
        event.preventDefault();
        event.stopPropagation();
        setFilterOpen(false);
        filterControl.current?.querySelector<HTMLElement>(".picker-filter__trigger")?.focus();
        return;
      }
      if (busy) return;
      event.preventDefault();
      event.stopPropagation();
      props.onClose();
    };
    window.addEventListener("keydown", onEscape, true);
    return () => window.removeEventListener("keydown", onEscape, true);
  }, [busy, filterOpen, props.onClose]);

  function applyFilter() {
    if (parsedFilterDraft.length === 0) return;
    setFilterApplied(parsedFilterDraft);
    setFilterEnabled(true);
    setFilterOpen(false);
  }
  function useBaseFilter() {
    setFilterDraft(baseFilterExtensions.join(", "));
    setFilterApplied(baseFilterExtensions);
    setFilterEnabled(baseFilterExtensions.length > 0);
    setFilterOpen(false);
  }
  function disableFilter() {
    setFilterEnabled(false);
    setFilterOpen(false);
  }

  useEffect(() => {
    if (storeParent === ROOT.id && !search && !page && !loading && !error) {
      setShortcuts(entries.filter(entry => entry.directory && entry.key !== exclude).slice(0, 10));
    }
  }, [storeParent, search, page, loading, error, entries, exclude]);

  useLayoutEffect(() => {
    const element = dialog.current;
    if (!element) return;
    const ownerWindow = dialogAnchor.current?.closest<HTMLElement>(".shell-window") ?? null;
    // Stay inside the requesting window's stacking context so other OS windows
    // can focus and come above the picker; it is not globally always-on-top.
    const host = ownerWindow?.closest<HTMLElement>(".window-position")
      ?? document.querySelector<HTMLElement>(".shell");
    if (host) setPortalHost(host);
    const next = initialWindowRect(element, ownerWindow);
    windowRectRef.current = next;
    setWindowRect(next);
  }, []);

  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    const ownerWindow = dialogAnchor.current?.closest<HTMLElement>(".shell-window") ?? null;
    const ownerContent = ownerWindow?.querySelector<HTMLElement>(":scope > .shell-window__content") ?? null;
    const previousInert = ownerContent?.inert ?? false;
    // Keep the picker modal only to the requesting app, never to the whole OS.
    if (ownerContent) ownerContent.inert = true;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // Non-modal native dialog: other OS windows stay interactive while the
    // requesting app's content is locked by inert above.
    if (!element.open) element.open = true;
    element.querySelector<HTMLElement>("[data-autofocus]")?.focus();
    return () => {
      interactionCleanup.current?.();
      interactionCleanup.current = null;
      if (element.open) element.close();
      if (ownerContent) ownerContent.inert = previousInert;
      if (previous?.isConnected) previous.focus();
    };
  }, [portalHost]);

  const focusedWindowId = shellContext.state?.focusedWindowId;
  useEffect(() => {
    if (!portalHost) return;
    if (ownerWindowId && focusedWindowId !== ownerWindowId) return;
    const element = dialog.current;
    if (!element || element.contains(document.activeElement)) return;
    const target = element.querySelector<HTMLElement>("[data-autofocus]")
      ?? element.querySelector<HTMLElement>("button, input, select, textarea, [tabindex]:not([tabindex='-1'])")
      ?? element;
    target.focus({ preventScroll: true });
  }, [focusedWindowId, ownerWindowId, portalHost]);

  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    const update = (width: number) => setCompact(width > 0 && width <= 980);
    const measure = () => update(element.getBoundingClientRect().width);
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(([entry]) => { if (entry) update(entry.contentRect.width); });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const onViewportResize = () => {
      const current = windowRectRef.current;
      const viewportWidth = window.innerWidth;
      const viewportHeight = window.innerHeight;
      const width = Math.min(current.width, Math.max(1, viewportWidth - WINDOW_MARGIN * 2));
      const height = Math.min(current.height, Math.max(1, viewportHeight - WINDOW_MARGIN * 2));
      const x = clampValue(current.x, WINDOW_MARGIN, viewportWidth - width - WINDOW_MARGIN);
      const y = clampValue(current.y, WINDOW_MARGIN, viewportHeight - height - WINDOW_MARGIN);
      const next = { x, y, width, height };
      windowRectRef.current = next;
      setWindowRect(next);
    };
    window.addEventListener("resize", onViewportResize);
    return () => window.removeEventListener("resize", onViewportResize);
  }, []);

  const addressPath = useMemo(() => userHomePath(username, nav.trail.slice(1).map((crumb) => crumb.name).join("/")), [nav, username]);

  const crumbs = useMemo<PathCrumb[]>(() => [
    { key: ROOT.id, label: t("files.root"), ...(nav.trail.length > 1 ? { ariaLabel: t("filesBridge.backToFiles") } : {}) },
    ...nav.trail.slice(1).map((crumb) => ({ key: crumb.id, label: crumb.name }))
  ], [nav, t]);

  async function crumbOptions(index: number): Promise<readonly PathOption[]> {
    const request = live?.request;
    if (!request || nav.place.kind !== "store") return [];
    const parent = nav.trail[index]?.id ?? ROOT.id;
    try {
      const response = await request(`/api/v1/files?parent=${encodeURIComponent(parent)}&limit=200&offset=0`, {
        credentials: "same-origin",
        cache: "no-store"
      });
      if (!response.ok) return [];
      const next = (await response.json()) as { id: string; name: string; directory: boolean }[];
      if (!Array.isArray(next)) return [];
      return next.filter((entry) => entry.directory).map((entry) => ({
        label: entry.name,
        onSelect: () => navigate(() => explorer.navigate({
          place: { kind: "store" },
          trail: [...nav.trail.slice(0, index + 1), { id: entry.id, name: entry.name }],
          segments: []
        }))
      }));
    } catch {
      return [];
    }
  }

  async function submitAddress(input: string) {
    const parsed = parseRumahlPath(input, username);
    if (!parsed || !live) return;
    let device: string;
    try { device = browserProfile().id; } catch { device = ""; }
    try {
      const target = await resolveRumahlPath(live.request, parsed, device, new AbortController().signal);
      const trail = target.trail;
      if (target.directory && target.area === "home" && trail) {
        navigate(() => explorer.navigate({
          place: { kind: "store" },
          trail: [ROOT, ...trail.map((entry) => ({ id: entry.id, name: entry.name }))],
          segments: []
        }));
      }
    } catch {
      // Keep the current folder if the typed address cannot be resolved.
    }
  }

  function navigateCrumb(index: number) {
    if (nav.place.kind !== "store" || index >= nav.trail.length) return;
    navigate(() => explorer.navigate({ ...nav, trail: nav.trail.slice(0, index + 1), segments: [] }));
  }

  useEffect(() => {
    if (!loading && focusAfterNavigation.current) {
      focusAfterNavigation.current = false;
      if (document.activeElement?.matches("input, textarea")) return;
      const firstItem = surface.current?.querySelector<HTMLElement>("[data-file-focus]");
      (firstItem ?? surface.current)?.focus({ preventScroll: true });
    }
  }, [loading]);

  function navigate(action: () => void) {
    setInvalidUpload(false);
    focusAfterNavigation.current = true;
    setSelection(new Set());
    setSearch("");
    setPage(0);
    action();
  }
  function select(item: Item, toggle = false) {
    setInvalidUpload(false);
    explorer.clearError();
    if (props.mode === "save" && !item.directory) setName(item.name);
    setSelection(previous => {
      if (!multiple || !toggle || item.directory || first?.directory) return new Set([item.key]);
      const next = new Set(previous);
      if (next.has(item.key)) next.delete(item.key);
      else if (next.size < MAX_PICKS) next.add(item.key);
      return next;
    });
  }
  function open(item: Item) {
    if (unavailable) return;
    if (item.directory) navigate(() => explorer.open(item));
    else if (props.mode === "open") props.onOpen(item);
    else select(item);
  }
  function confirm() {
    if (disabled) return;
    if (props.mode === "folder") props.onChoose(folder);
    else if (first?.directory) {
      if (props.mode === "open" && allowFolders) props.onOpen(first);
      else open(first);
    }
    else if (props.mode === "save") props.onSave(storeParent, name.trim());
    else if (props.mode === "grant") props.onGrant(picked);
    else if (first) props.onOpen(first);
  }
  function selectFolder() {
    if (props.mode !== "open" || !allowFolders) return;
    if (first?.directory) props.onOpen(first);
    else props.onOpen({ key: current.id, name: current.name, directory: true, size: 0, modified: 0, host: false });
  }
  const primaryLabel = multiple ? "filesBridge.grant" : foldersOnly ? "files.chooseFolder"
    : props.mode === "save" && !enterFolder ? "files.save"
      : props.mode === "open" && enterFolder && allowFolders ? "files.chooseFolder" : "files.open";

  const viewProps: ViewProps = {
    picker: true, items, selected: selection, writable: false, hostView: false,
    onSelect: (item, event) => select(item, event.metaKey || event.ctrlKey),
    onSelectAll: () => {
      if (multiple) setSelection(new Set(items.filter(item => !item.directory).slice(0, MAX_PICKS).map(item => item.key)));
    },
    onOpen: open,
    renderAction: item => item.directory
      ? <button className="picker-enter" type="button" aria-label={item.name + "/"} title={t("files.open")} onClick={() => open(item)}><ChevronRightIcon /></button>
      : multiple ? <input type="checkbox" aria-label={item.name} checked={selection.has(item.key)}
          disabled={!selection.has(item.key) && selection.size >= MAX_PICKS} onChange={() => select(item, true)} /> : null
  };
  const cancel = () => { if (!busy) props.onClose(); };

  function beginInteraction(mode: ResizeMode, event: ReactPointerEvent<HTMLElement>) {
    if (event.button !== 0) return;
    const element = dialog.current;
    if (!element) return;
    event.preventDefault();
    event.stopPropagation();
    interactionCleanup.current?.();
    element.classList.add("is-interacting");
    const viewportWidth = window.innerWidth;
    const viewportHeight = window.innerHeight;
    const startRect = { ...windowRectRef.current };
    const startX = event.clientX;
    const startY = event.clientY;
    const minWidth = Math.min(MIN_WINDOW_WIDTH, Math.max(1, viewportWidth - WINDOW_MARGIN * 2));
    const minHeight = Math.min(MIN_WINDOW_HEIGHT, Math.max(1, viewportHeight - WINDOW_MARGIN * 2));
    let latest = startRect;
    const onMove = (moveEvent: PointerEvent) => {
      if (moveEvent.pointerId !== event.pointerId) return;
      const dx = moveEvent.clientX - startX;
      const dy = moveEvent.clientY - startY;
      let { x, y, width, height } = startRect;
      if (mode === "move") {
        x = clampValue(startRect.x + dx, WINDOW_MARGIN, viewportWidth - startRect.width - WINDOW_MARGIN);
        y = clampValue(startRect.y + dy, WINDOW_MARGIN, viewportHeight - startRect.height - WINDOW_MARGIN);
      } else {
        if (mode.includes("e")) width = clampValue(startRect.width + dx, minWidth, viewportWidth - WINDOW_MARGIN - startRect.x);
        if (mode.includes("s")) height = clampValue(startRect.height + dy, minHeight, viewportHeight - WINDOW_MARGIN - startRect.y);
        if (mode.includes("w")) {
          const right = startRect.x + startRect.width;
          x = clampValue(startRect.x + dx, WINDOW_MARGIN, right - minWidth);
          width = right - x;
        }
        if (mode.includes("n")) {
          const bottom = startRect.y + startRect.height;
          y = clampValue(startRect.y + dy, WINDOW_MARGIN, bottom - minHeight);
          height = bottom - y;
        }
      }
      latest = { x, y, width, height };
      windowRectRef.current = latest;
      element.style.left = `${x}px`;
      element.style.top = `${y}px`;
      element.style.width = `${width}px`;
      element.style.height = `${height}px`;
    };
    const finish = (finishEvent: PointerEvent) => {
      if (finishEvent.pointerId !== event.pointerId) return;
      interactionCleanup.current?.();
      interactionCleanup.current = null;
      setWindowRect(latest);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
    interactionCleanup.current = () => {
      element.classList.remove("is-interacting");
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
    };
  }

  function beginMove(event: ReactPointerEvent<HTMLElement>) {
    if ((event.target as Element).closest("button, input, select, textarea, a, [role='button'], .files-path, .files-topbar__group, .files-topbar__search")) return;
    beginInteraction("move", event);
  }

  const resizeHandles: ResizeMode[] = ["n", "s", "e", "w", "ne", "nw", "se", "sw"];

  const pickerWindow = <dialog
    ref={dialog}
    className="rumahl-modal explorer-dialog explorer-window"
    role="dialog"
    aria-modal="false"
    aria-labelledby={titleId}
    aria-describedby={props.description ? descriptionId : undefined}
    style={{ left: windowRect.x, top: windowRect.y, width: windowRect.width, height: windowRect.height }}
    onCancel={(event) => { event.preventDefault(); cancel(); }}
    onPointerDown={(event) => {
      event.stopPropagation();
      if (ownerWindowId && shellContext.dispatch && shellContext.state?.focusedWindowId !== ownerWindowId) {
        shellContext.dispatch({ type: "focus-window", id: ownerWindowId });
      }
    }}
    onKeyDown={(event) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        cancel();
      } else {
        event.stopPropagation();
      }
    }}
  >
    <h2 id={titleId} className="visually-hidden">{props.title}</h2>
    <header className="explorer-window__topbar" onPointerDown={beginMove}>
      <Topbar
        nav={nav}
        addressPath={addressPath}
        crumbs={crumbs}
        advanced
        compact={compact}
        writable={false}
        busy={explorer.busy}
        canBack={explorer.canBack}
        canForward={explorer.canForward}
        canUp={explorer.canUp}
        canPaste={false}
        view={view}
        search={search}
        onNavigate={explorer.navigate}
        onAddress={submitAddress}
        onNavigateCrumb={navigateCrumb}
        onCrumbOptions={crumbOptions}
        onBack={() => navigate(explorer.back)}
        onForward={() => navigate(explorer.forward)}
        onUp={() => navigate(explorer.up)}
        onView={setView}
        onSearch={value => { setSelection(new Set()); setPage(0); setSearch(value); }}
        onNewFolder={() => {}}
        onNewFile={() => {}}
        onUpload={() => uploadInput.current?.click()}
        onPaste={() => {}}
      />
    </header>
    <div className="explorer-window__browser" inert={busy} onKeyDown={event => event.stopPropagation()}>
      <div className="files-app picker-browser" data-view={view} {...drop.handlers}>
        {drop.overlay}
        <Sidebar nav={nav} advanced={false} shortcuts={shortcuts} inert={busy}
          onNavigate={(next) => navigate(() => explorer.navigate(next))} />
        <div className="files-app__main">
          {compact ? <>
            <div className="files-address">
              <FolderIcon className="files-address__icon" />
              <PathBar path={addressPath} crumbs={crumbs} advanced busy={explorer.busy}
                onNavigate={navigateCrumb} onOptions={crumbOptions} onSubmit={submitAddress} />
            </div>
            <Toolbar writable={false} busy={explorer.busy} canBack={explorer.canBack} canForward={explorer.canForward}
              canUp={explorer.canUp} canPaste={false} view={view} search={search}
              onBack={() => navigate(explorer.back)} onForward={() => navigate(explorer.forward)} onUp={() => navigate(explorer.up)}
              onView={setView} onSearch={value => { setSelection(new Set()); setPage(0); setSearch(value); }}
              onNewFolder={() => {}} onNewFile={() => {}} onUpload={() => uploadInput.current?.click()} onPaste={() => {}} />
          </> : null}
          <div ref={surface} tabIndex={-1} key={JSON.stringify([storeParent, page, search])} className="files-surface" aria-busy={loading}
            onClick={event => { if (event.target === event.currentTarget) setSelection(new Set()); }}>
            {!live || (error && !entries.length) ? <p className="picker-message" role="alert">{t(error ? `files.${error}` : "filesBridge.unavailable")} <Button size="sm" onClick={explorer.refresh}>{t("files.refresh")}</Button></p>
              : loading ? <><span className="visually-hidden" role="status">{t("files.loading")}</span><FilesSkeleton view={view} /></>
              : !items.length ? <p className="picker-message" role="status">{t(search ? "files.noMatches" : foldersOnly ? "files.noFolders" : pictureUpload ? "profile.noPictures" : noMatchingFiles ? "files.noMatchingFiles" : "files.empty", { filter: filterDisplayLabel })}</p>
              : view === "grid" ? <FileGrid {...viewProps} /> : <FileList {...viewProps} />}
          </div>
          {pages > 1 ? <nav className="files-pager" aria-label={t("files.pages")}>
            <button type="button" className="files-pager__button" disabled={!page} onClick={() => { setSelection(new Set()); setPage(page - 1); }}>{t("files.previousPage")}</button>
            <span>{t("files.pageOf", { page: page + 1, pages })}</span>
            <button type="button" className="files-pager__button" disabled={page + 1 >= pages} onClick={() => { setSelection(new Set()); setPage(page + 1); }}>{t("files.nextPage")}</button>
          </nav> : null}
        </div>
      </div>
    </div>
    <footer className="explorer-window__footer">
      {(props.description || multiple || error || invalidUpload || props.error) ? <div className="explorer-window__footer-copy">
        {props.description ? <p id={descriptionId} className="explorer-window__description">{props.description}</p> : null}
        {multiple ? props.children : null}
        {error && entries.length ? <p role="alert">{t(`files.${error}`)}</p>
          : invalidUpload || props.error ? <p role="alert">{invalidUpload ? (pictureUpload ? t("profile.imageError") : t("files.uploadFilterError", { filter: filterDisplayLabel })) : props.error}</p> : null}
      </div> : null}
      <div className="explorer-window__footer-bar">
        <div className="explorer-window__footer-fields">
          <div className="explorer-window__meta">
            {foldersOnly ? <span className="picker-filter" title={t("files.filter")}>
              <FilterIcon className="picker-filter__icon" />
              <span className="picker-filter__label">{programFilter.label}</span>
            </span> : <div className="picker-filter-control" ref={filterControl}>
              <button type="button"
                className={`picker-filter picker-filter__trigger${filterActive ? "" : " is-off"}`}
                aria-haspopup="dialog" aria-expanded={filterOpen}
                aria-label={`${t("files.filter")}: ${filterDisplayLabel}`}
                onClick={() => setFilterOpen(open => !open)}>
                <FilterIcon className="picker-filter__icon" />
                <span className="picker-filter__label">{filterDisplayLabel}</span>
                <ChevronRightIcon className="picker-filter__chevron" />
              </button>
              {filterOpen ? <div className="picker-filter-panel" role="menu" aria-label={t("files.filter")}>
                <div className="picker-filter-options" role="group" aria-label={t("files.filter")}>
                  <button type="button" role="menuitemradio" aria-checked={!filterActive}
                    className={`picker-filter-option${!filterActive ? " is-selected" : ""}`} onClick={disableFilter}>
                    <span className="picker-filter-option__check" aria-hidden="true">{!filterActive ? "✓" : ""}</span>
                    <span>{t("files.filter.all")}</span>
                  </button>
                  {baseFilterExtensions.length > 0 ? <button type="button" role="menuitemradio" aria-checked={baseFilterActive}
                    className={`picker-filter-option${baseFilterActive ? " is-selected" : ""}`} onClick={useBaseFilter}>
                    <span className="picker-filter-option__check" aria-hidden="true">{baseFilterActive ? "✓" : ""}</span>
                    <span>{programFilter.label}</span>
                  </button> : null}
                </div>
                <div className="picker-filter-panel__custom">
                  <label className="picker-filter-panel__field" htmlFor={`${titleId}-filter`}>
                    <span>{t("files.filter.custom")}</span>
                    <RumahlTextArea id={`${titleId}-filter`} className="picker-filter-textarea" rows={3} value={filterDraft}
                      aria-label={t("files.filter.extensions")}
                      placeholder={t("files.filter.extensionsHint")}
                      spellCheck={false}
                      autoCapitalize="none"
                      onChange={event => setFilterDraft(event.target.value)}
                      onKeyDown={event => {
                        if (event.key === "Enter" && !event.shiftKey) {
                          event.preventDefault();
                          applyFilter();
                        } else if (event.key === "Escape") {
                          event.preventDefault();
                          event.stopPropagation();
                          setFilterOpen(false);
                          filterControl.current?.querySelector<HTMLElement>(".picker-filter__trigger")?.focus();
                        }
                      }} />
                    {parsedFilterDraft.length > 4 ? <div className="picker-filter-chips" aria-hidden="true">
                      {parsedFilterDraft.map(extension => <span key={extension} className="picker-filter-chip">.{extension}</span>)}
                    </div> : null}
                    <small>{t("files.filter.extensionsHelp")}</small>
                  </label>
                  {filterDraft.trim().length > 0 && parsedFilterDraft.length === 0
                    ? <p className="picker-filter-panel__hint">{t("files.filter.needExtension")}</p>
                    : null}
                  <div className="picker-filter-panel__actions">
                    <button type="button" className="picker-filter-panel__reset" onClick={useBaseFilter}>
                      {t("files.filter.reset")}
                    </button>
                    <Button size="sm" variant="primary" disabled={parsedFilterDraft.length === 0}
                      onClick={applyFilter}>{t("files.filter.apply")}</Button>
                  </div>
                </div>
              </div> : null}
            </div>}
          </div>
          {props.mode === "save" ? <label className="picker-name">{t("files.name")}
            <input className="rumahl-input" data-autofocus value={name} maxLength={255}
              onFocus={event => event.target.setSelectionRange(0, name.lastIndexOf(".") > 0 ? name.lastIndexOf(".") : name.length)}
              onChange={event => { setName(event.target.value); setSelection(new Set()); }}
              onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); confirm(); } }} />
          </label> : null}
        </div>
        <div className="explorer-window__footer-actions">
          {props.mode === "open" && <>
            <input ref={uploadInput} hidden type="file" multiple={!pictureUpload} accept={uploadAccept}
              onChange={event => { upload(Array.from(event.target.files ?? [])); event.target.value = ""; }} />
            <Button className="picker-upload" disabled={!uploadEnabled} type="button" onClick={() => uploadInput.current?.click()}>
              <UploadIcon />{t("files.uploadAction")}
            </Button>
          </>}
          {showFolderAction ? (
            <Button className="picker-folder-action" disabled={busy} type="button" onClick={selectFolder}>
              <FolderIcon />{t("files.selectFolder")}
            </Button>
          ) : null}
          <Button variant="ghost" type="button" disabled={busy} onClick={cancel}>{t(multiple ? "filesBridge.decline" : "files.cancel")}</Button>
          <Button variant="primary" type="button" disabled={disabled} onClick={confirm}>{t(primaryLabel)}</Button>
        </div>
      </div>
    </footer>
    {resizeHandles.map((mode) => <span
      key={mode}
      className={`explorer-window__resize explorer-window__resize--${mode}`}
      aria-hidden="true"
      onPointerDown={(event) => beginInteraction(mode, event)}
    />)}
  </dialog>;
  const anchor = <span ref={dialogAnchor} hidden aria-hidden="true" />;
  if (typeof document === "undefined") return <>{anchor}{pickerWindow}</>;
  const host = portalHost ?? (dialogAnchor.current
    ? dialogAnchor.current.closest<HTMLElement>(".shell-window")?.closest<HTMLElement>(".window-position")
      ?? document.querySelector<HTMLElement>(".shell")
    : null);
  return <>{anchor}{host ? createPortal(pickerWindow, host) : pickerWindow}</>;
}
