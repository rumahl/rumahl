import { useCallback, useContext, useEffect, useId, useMemo, useRef, useState, type ClipboardEvent as ReactClipboardEvent, type DragEvent as ReactDragEvent, type KeyboardEvent, type MouseEvent as ReactMouseEvent } from "react";
import { Button } from "../../components/Button";
import { createPortal } from "react-dom";
import { ContextMenu, IconButton, RumahlCheckbox, RumahlDialog, RumahlSelect, useContextMenu, type ContextMenuEntry } from "@rumahl/ui/components";
import { CheckIcon, CopyIcon, CutIcon, DocumentIcon, PasteIcon, RedoIcon, RefreshIcon, SelectAllIcon, SlidersIcon, UndoIcon, WindowCloseIcon, WindowStackIcon } from "../../icons";
import { readClipboardText, writeClipboardText } from "../clipboard";
import { useAppTopbarHost } from "../../components/ProtectedWindow";
import { TopbarWindowContext, useRegisterTopbarActions } from "../../shell/TopbarActions";
import { EditorToolIcon, type EditorTool } from "./EditorToolIcon";
import { useI18n } from "../../i18n";
import { browserProfile } from "../../preferences/storage";
import { useWindowLocation } from "../../routing/window-location";
import { useShell, WINDOW_CLOSE_REQUEST, type WindowCloseRequest } from "../../shell/ShellContext";
import { hostContentUrl, writeHostFile } from "../fsClient";
import { fileOpenMessage, useFileOpener } from "../files/openFile";
import { ExplorerDialog } from "../files/ExplorerDialog";
import { FolderIcon } from "../files/icons";
import { MarkdownDocument, htmlToMarkdown, isMarkdownFile, markdownToHtml } from "./markdown";
import { EDITOR_OPTIONS_CHANGED, EDITOR_OPTIONS_KEY, readEditorOptions, storeEditorOptions, type EditorOptions, type MarkdownView } from "./editor-options";
import "./editor.css";

/**
 * Native text editor.
 *
 * Markdown files open in a Word-like rich surface: headings, bold, lists and
 * quotes appear formatted while writing, so the author never types `#`, `**` or
 * `---`. The file stays Markdown on disk; the rich DOM is serialized back on
 * save. Source files use a monospace textarea.
 */
const MAX_EDIT_BYTES = 2 * 1024 * 1024;
const textDecoder = new TextDecoder("utf-8", { fatal: true });
const BLOCK_FORMATS = ["p", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre"] as const;
type BlockFormat = typeof BLOCK_FORMATS[number];

function isBlockFormat(value: string): value is BlockFormat {
  return BLOCK_FORMATS.some(format => format === value);
}

interface EditorTarget {
  name: string;
  id?: string;
  host?: { area: "apps" | "system" | "home" | "shared"; path: string };
}

function readTarget(search: string): EditorTarget | null {
  const params = new URLSearchParams(search);
  const name = params.get("name")?.slice(0, 255) ?? "";
  const id = params.get("id");
  if (id && /^[a-zA-Z0-9._-]{1,255}$/.test(id)) return { name: name || id, id };
  const path = params.get("path");
  if (params.get("source") === "host" && path !== null && path.length <= 2048) {
    const raw = params.get("area");
    const area = raw === "system" ? "system" : raw === "home" ? "home" : raw === "shared" ? "shared" : "apps";
    return { name: name || path.split("/").at(-1) || path, host: { area, path } };
  }
  return null;
}

function decodeText(buffer: ArrayBuffer): string | null {
  if (buffer.byteLength > MAX_EDIT_BYTES) throw new Error("limit");
  try {
    const text = textDecoder.decode(buffer);
    return text.includes("\u0000") ? null : text;
  } catch {
    return null;
  }
}

type LoadState = "loading" | "ready" | "missing" | "binary" | "limit" | "unavailable";

interface TabStatus {
  target: EditorTarget | null;
  dirty: boolean;
  saving: boolean;
}

interface EditorDraft {
  target: EditorTarget | null;
  text: string;
  savedText: string;
  markdown: boolean;
  cursor: { line: number; column: number };
}

interface EditorTab extends TabStatus {
  id: number;
  initialTarget: EditorTarget | null;
  draft?: EditorDraft;
}

function makeTab(id: number, target: EditorTarget | null, draft?: EditorDraft): EditorTab {
  return {
    id, initialTarget: target, target, dirty: draft ? draft.savedText !== draft.text : false, saving: false,
    ...(draft ? { draft } : {})
  };
}

const EDITOR_TAB_DRAG = "application/x-rumahl-editor-tab";

interface TabTransfer {
  owner: string;
  id: number;
  read: () => EditorDraft | undefined;
  remove: () => void;
}

let draggedTab: TabTransfer | null = null;
const pendingWindows = new Map<string, TabTransfer>();

function isEditorTabDrag(data: DataTransfer | null) {
  return draggedTab !== null && data?.types.includes(EDITOR_TAB_DRAG);
}

function isDesktopDrop(target: EventTarget | null) {
  return target instanceof Element && target.closest(".shell") &&
    !target.closest(".window-position, .os-dock, .topbar, .menubar, .desktop-icon, .desktop-widget, [role=dialog], button, a");
}

function fileKey(target: EditorTarget | null) {
  return target?.host ? `host:${target.host.area}:${target.host.path}` : target?.id;
}

/** Only http(s) and inline raster image URLs are accepted; the result is URI-normalized. */
function safeImageUrl(raw: string): string | null {
  const url = raw.trim();
  if (!url || url.length > 4096 || Array.from(url).some((char) => char.charCodeAt(0) < 32 || char.charCodeAt(0) === 127)) return null;
  if (!/^(?:https?:\/\/|data:image\/)/i.test(url)) return null;
  try {
    const normalized = encodeURI(decodeURI(url));
    return /^(?:https?:\/\/|data:image\/)/i.test(normalized) ? normalized : null;
  } catch {
    return null;
  }
}

export function EditorApp() {
  const location = useWindowLocation() ?? "";
  const { t } = useI18n();
  const { open, dispatch } = useShell();
  const topbarWindow = useContext(TopbarWindowContext);
  const lastLocation = useRef(location);
  const nextId = useRef(1);
  const [tabs, setTabs] = useState(() => [makeTab(0, readTarget(location.split("?")[1] ?? ""))]);
  const [active, setActive] = useState(0);
  const [closing, setClosing] = useState<number | null>(null);
  const tabList = useRef<HTMLDivElement>(null);
  const tabGroupId = useId();
  const draftReaders = useRef(new Map<number, () => EditorDraft | undefined>());
  const [dropIndex, setDropIndex] = useState<number | null>(null);
  const [dragging, setDragging] = useState<number | null>(null);
  const registerDraft = useCallback((id: number, read: () => EditorDraft | undefined) => {
    draftReaders.current.set(id, read);
    return () => { draftReaders.current.delete(id); };
  }, []);
  const [confirmWindowClose, setConfirmWindowClose] = useState<(() => void) | null>(null);

  useEffect(() => {
    if (!topbarWindow) return;
    function requestCloseWindow(event: Event) {
      const { id, confirm } = (event as CustomEvent<WindowCloseRequest>).detail;
      if (id !== topbarWindow) return;
      if (tabs.some(tab => tab.saving)) { event.preventDefault(); return; }
      if (!tabs.some(tab => tab.dirty)) return;
      event.preventDefault();
      dispatch({ type: "close-app-switcher" });
      dispatch({ type: "focus-window", id });
      if (location) open(location);
      setConfirmWindowClose(() => confirm);
    }
    window.addEventListener(WINDOW_CLOSE_REQUEST, requestCloseWindow);
    return () => window.removeEventListener(WINDOW_CLOSE_REQUEST, requestCloseWindow);
  }, [topbarWindow, tabs, dispatch, open, location]);

  function activate(id: number, focus = false) {
    setActive(id);
    const button = tabList.current?.querySelector<HTMLButtonElement>(`[data-tab-id="${id}"]`);
    button?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    if (focus) button?.focus();
  }

  function newTab(target: EditorTarget | null = null) {
    const key = fileKey(target);
    const existing = key ? tabs.find(tab => fileKey(tab.target) === key) : undefined;
    if (existing) { activate(existing.id); return; }
    const tab = makeTab(nextId.current++, target);
    // Reuse a pristine untitled tab when opening a file.
    const empty = target && tabs.find(item => item.id === active && !item.target && !item.dirty && !item.saving);
    setTabs(current => empty ? current.map(item => item.id === empty.id ? tab : item) : [...current, tab]);
    setActive(tab.id);
  }

  useEffect(() => {
    if (lastLocation.current === location) return;
    lastLocation.current = location;
    const target = readTarget(location.split("?")[1] ?? "");
    if (target) newTab(target);
  }, [location]);

  const updateTab = useCallback((id: number, status: TabStatus) => {
    setTabs(current => current.map(tab => tab.id === id ? { ...tab, ...status } : tab));
  }, []);

  useEffect(() => {
    tabList.current?.querySelector(`[data-tab-id="${active}"]`)?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  }, [active, tabs.length]);

  function closeTab(id: number, moving = false) {
    const index = tabs.findIndex(tab => tab.id === id);
    if (index < 0 || tabs[index]?.saving) return;
    const closingFile = fileKey(tabs[index]?.target ?? null);
    if (closingFile && closingFile === fileKey(readTarget(location.split("?")[1] ?? ""))) {
      const instance = new URLSearchParams(location.split("?")[1]).get("editorWindow");
      const base = instance ? `/app/editor?editorWindow=${encodeURIComponent(instance)}` : "/app/editor";
      if (moving && topbarWindow) dispatch({ type: "set-window-location", id: topbarWindow, location: base });
      else open(base);
    }
    const remaining = tabs.filter(tab => tab.id !== id);
    if (!remaining.length) remaining.push(makeTab(nextId.current++, null));
    setTabs(remaining);
    if (id === active) setActive(remaining[Math.min(index, remaining.length - 1)]!.id);
    setClosing(null);
  }

  function requestClose(tab: EditorTab) {
    if (tab.saving) return;
    if (tab.dirty) setClosing(tab.id);
    else closeTab(tab.id);
  }

  function newWindow() {
    open(`/app/editor?editorWindow=${crypto.randomUUID()}`);
  }

  function receiveTab(transfer: TabTransfer, index: number, replaceBlank = false) {
    const draft = transfer.read();
    if (!draft) return;
    const incoming = makeTab(nextId.current++, draft.target, draft);
    setTabs(current => {
      if (replaceBlank) return [incoming];
      return [...current.slice(0, index), incoming, ...current.slice(index)];
    });
    setActive(incoming.id);
    transfer.remove();
  }

  useEffect(() => {
    const instance = new URLSearchParams(location.split("?")[1]).get("editorWindow");
    const transfer = instance ? pendingWindows.get(instance) : undefined;
    if (!instance || !transfer) return;
    pendingWindows.delete(instance);
    receiveTab(transfer, 0, true);
  }, [location]);

  useEffect(() => {
    function dragOverDesktop(event: DragEvent) {
      if (draggedTab?.owner !== tabGroupId || !isEditorTabDrag(event.dataTransfer) || !isDesktopDrop(event.target)) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
    }

    function dropOnDesktop(event: DragEvent) {
      const transfer = draggedTab;
      if (!transfer || transfer.owner !== tabGroupId || !isEditorTabDrag(event.dataTransfer) || !isDesktopDrop(event.target)) return;
      event.preventDefault();
      const instance = crypto.randomUUID();
      pendingWindows.set(instance, transfer);
      // If navigation is cancelled, the document stays in the source window.
      window.setTimeout(() => pendingWindows.delete(instance), 15_000);
      open(`/app/editor?editorWindow=${instance}`);
      draggedTab = null;
      setDragging(null);
    }
    document.addEventListener("dragover", dragOverDesktop);
    document.addEventListener("drop", dropOnDesktop);
    return () => {
      document.removeEventListener("dragover", dragOverDesktop);
      document.removeEventListener("drop", dropOnDesktop);
    };
  }, [open, tabGroupId]);

  function beginTabDrag(event: ReactDragEvent, tab: EditorTab) {
    if (tab.saving || !draftReaders.current.get(tab.id)?.()) { event.preventDefault(); return; }
    draggedTab = {
      owner: tabGroupId,
      id: tab.id,
      read: () => draftReaders.current.get(tab.id)?.(),
      remove: () => { setDragging(null); closeTab(tab.id, true); }
    };
    event.dataTransfer.setData(EDITOR_TAB_DRAG, tabGroupId);
    event.dataTransfer.effectAllowed = "move";
    setDragging(tab.id);
  }

  function tabInsertion(event: ReactDragEvent) {
    const list = tabList.current;
    if (!list || !event.target || !(event.target instanceof Node) || !list.contains(event.target)) return tabs.length;
    const rtl = getComputedStyle(list).direction === "rtl";
    const nodes = Array.from(list.querySelectorAll(".editor-tab"));
    const next = nodes.findIndex(node => {
      const rect = node.getBoundingClientRect();
      return rtl ? event.clientX > rect.left + rect.width / 2 : event.clientX < rect.left + rect.width / 2;
    });
    return next === -1 ? tabs.length : next;
  }

  function moveTab(id: number, insertion: number) {
    setTabs(current => {
      const from = current.findIndex(tab => tab.id === id);
      if (from < 0) return current;
      const next = [...current];
      const [tab] = next.splice(from, 1);
      next.splice(insertion > from ? insertion - 1 : insertion, 0, tab!);
      return next;
    });
  }

  function dropTab(event: ReactDragEvent) {
    const transfer = draggedTab;
    if (!transfer || !isEditorTabDrag(event.dataTransfer)) return;
    event.preventDefault();
    event.stopPropagation();
    const insertion = tabInsertion(event);
    if (transfer.owner === tabGroupId) {
      moveTab(transfer.id, insertion);
      activate(transfer.id);
    } else {
      receiveTab(transfer, insertion);
      if (location) open(location);
    }
    draggedTab = null;
    setDropIndex(null);
    setDragging(null);
  }

  return <div className="editor-workspace"
    onDragOver={event => {
      if (!isEditorTabDrag(event.dataTransfer)) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "move";
      setDropIndex(tabInsertion(event));
    }}
    onDragLeave={event => {
      if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) setDropIndex(null);
    }}
    onDrop={dropTab}>
    <div className="editor-tabs">
      <div className="editor-tabs__list" ref={tabList} role="tablist" aria-label={t("editor.tabs")}
        onKeyDown={event => {
          const index = tabs.findIndex(tab => tab.id === active);
          if (event.key === "Delete" && index >= 0) {
            event.preventDefault();
            requestClose(tabs[index]!);
            return;
          }
          const direction = getComputedStyle(event.currentTarget).direction === "rtl" ? -1 : 1;
          const offset = event.key === "ArrowLeft" ? -direction : event.key === "ArrowRight" ? direction : 0;
          if (offset && event.altKey && index >= 0) {
            event.preventDefault();
            moveTab(active, Math.max(0, Math.min(tabs.length, index + (offset > 0 ? 2 : -1))));
            return;
          }
          const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 :
            offset ? (index + offset + tabs.length) % tabs.length : -1;
          if (next < 0) return;
          event.preventDefault();
          activate(tabs[next]!.id, true);
        }}>
        {tabs.map((tab, index) => {
          const name = tab.target?.name ?? t("editor.untitled");
          return <div key={tab.id} className="editor-tab" role="presentation" data-active={tab.id === active}
            data-dragging={dragging === tab.id} data-drop-before={dropIndex === index}
            data-drop-after={dropIndex === tabs.length && index === tabs.length - 1}
            draggable={!tab.saving} onDragStart={event => beginTabDrag(event, tab)}
            onDragEnd={() => {
              if (draggedTab?.owner === tabGroupId) draggedTab = null;
              setDragging(null);
              setDropIndex(null);
            }}>
            <button type="button" role="tab" data-tab-id={tab.id} aria-selected={tab.id === active}
              id={`${tabGroupId}-tab-${tab.id}`} aria-controls={`${tabGroupId}-panel-${tab.id}`}
              aria-label={tab.dirty ? `${name} · ${t("editor.dirty")}` : name}
              tabIndex={tab.id === active ? 0 : -1} title={name} onClick={() => activate(tab.id)}>
              <DocumentIcon className="editor-tab__icon" aria-hidden="true" />
              <span className="editor-tab__name">{name}</span>
              {tab.dirty ? <span className="editor-tab__dirty" aria-hidden="true" /> : null}
            </button>
            <button type="button" className="editor-tab__close" aria-label={t("editor.closeTab", { name })}
              disabled={tab.saving} onClick={() => requestClose(tab)}><WindowCloseIcon aria-hidden="true" /></button>
          </div>;
        })}
      </div>
      <button type="button" className="editor-tabs__add" aria-label={t("editor.newTab")} title={t("editor.newTab")}
        onClick={() => newTab()}>+</button>
      <IconButton size="sm" variant="ghost" label={t("editor.newWindow")} title={t("editor.newWindow")} onClick={newWindow}>
        <WindowStackIcon aria-hidden="true" />
      </IconButton>
    </div>
    {tabs.map(tab => <div key={tab.id} className="editor-workspace__panel" role="tabpanel"
      id={`${tabGroupId}-panel-${tab.id}`} aria-labelledby={`${tabGroupId}-tab-${tab.id}`} hidden={tab.id !== active}>
      <TopbarWindowContext value={tab.id === active ? topbarWindow : null}>
        <EditorDocument id={tab.id} initialTarget={tab.initialTarget} active={tab.id === active} updateTab={updateTab}
          draft={tab.draft} registerDraft={registerDraft}
          openTab={newTab} newWindow={newWindow} closeCurrentTab={() => requestClose(tab)} />
      </TopbarWindowContext>
    </div>)}
    <RumahlDialog open={confirmWindowClose !== null} onClose={() => setConfirmWindowClose(null)}
      title={t("editor.discard")} description={t("editor.closeWindowHelp")} application={t("editor.title")} destructive
      confirmLabel={t("editor.closeWindow")} cancelLabel={t("editor.keepEditing")}
      onConfirm={() => { confirmWindowClose?.(); setConfirmWindowClose(null); }} />
    <RumahlDialog open={closing !== null} onClose={() => setClosing(null)} title={t("editor.discard")}
      description={t("editor.discardHelp")} application={t("editor.title")} destructive
      confirmLabel={t("editor.closeCurrentTab")} cancelLabel={t("editor.keepEditing")}
      onConfirm={() => { if (closing !== null) closeTab(closing); }} />
  </div>;
}

function EditorDocument({ id, initialTarget, active, updateTab, openTab, newWindow, draft, registerDraft, closeCurrentTab }: {
  id: number;
  initialTarget: EditorTarget | null;
  draft: EditorDraft | undefined;
  registerDraft: (id: number, read: () => EditorDraft | undefined) => () => void;
  active: boolean;
  updateTab: (id: number, status: TabStatus) => void;
  openTab: (target?: EditorTarget | null) => void;
  newWindow: () => void;
  closeCurrentTab: () => void;
}) {
  const { t } = useI18n();
  const { live, open } = useShell();
  const resolveFile = useFileOpener();
  const [openError, setOpenError] = useState<string>();
  const topbarHost = useAppTopbarHost();
  const [draftMarkdown, setDraftMarkdown] = useState(draft?.markdown ?? false);
  const [target, setTarget] = useState(initialTarget);
  const [picker, setPicker] = useState<"open" | "save" | null>(null);
  const [createError, setCreateError] = useState<string>();
  const justCreated = useRef<EditorTarget | null>(null);
  const name = target?.name ?? t("editor.untitled");
  const markdown = target ? isMarkdownFile(target.name) : draftMarkdown;
  const defaultSaveName = target ? name : `${t("editor.untitled")}.${draftMarkdown ? "md" : "txt"}`;
  const [state, setState] = useState<LoadState>(draft || !target ? "ready" : "loading");
  const [text, setText] = useState(draft?.text ?? "");
  const [savedText, setSavedText] = useState(draft?.savedText ?? "");
  const [options, setOptions] = useState(readEditorOptions);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const { wrap, markdownView, lineNumbers, spellCheck } = options;

  function updateOptions(update: Partial<EditorOptions>) {
    const next = { ...readEditorOptions(options), ...update };
    storeEditorOptions(next);
    setOptions(next);
  }
  const [block, setBlock] = useState<BlockFormat>("p");
  const [format, setFormat] = useState({ bold: false, italic: false, strike: false, list: false, ordered: false });
  const [linkOpen, setLinkOpen] = useState(false);
  const [linkValue, setLinkValue] = useState("https://");
  const [editingLink, setEditingLink] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [reloadConfirm, setReloadConfirm] = useState(false);
  const [imageOpen, setImageOpen] = useState(false);
  const [imageValue, setImageValue] = useState("https://");
  const [imageAlt, setImageAlt] = useState("");
  const [moreOpen, setMoreOpen] = useState(false);
  const [cursor, setCursor] = useState(draft?.cursor ?? { line: 1, column: 1 });
  const contextMenu = useContextMenu();
  const [contextTarget, setContextTarget] = useState<{ target: "rich" | "source" | "preview"; selected: string; start: number; end: number } | null>(null);
  const formatRange = useRef<Range | null>(null);
  const moreRef = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const rich = useRef<HTMLDivElement>(null);
  const preview = useRef<HTMLDivElement>(null);
  const savedRange = useRef<Range | null>(null);
  const loaded = useRef<HTMLDivElement | null>(null);
  const gutter = useRef<HTMLDivElement>(null);
  const focusedOnce = useRef(false);
  const generation = useRef(0);

  // The user's own home is writable; installed apps and the system tree stay
  // read-only, exactly as in the file explorer.
  const readOnly = target?.host !== undefined && target.host.area !== "home" && target.host.area !== "shared";
  const dirty = !readOnly && text !== savedText;
  const transferable = useRef<EditorDraft | undefined>(undefined);
  transferable.current = state === "ready" && !saving ? { target, text, savedText, markdown, cursor } : undefined;
  useEffect(() => registerDraft(id, () => transferable.current), [id, registerDraft]);
  const words = useMemo(() => (text.trim() ? text.trim().split(/\s+/).length : 0), [text]);
  const showWrite = !markdown || markdownView !== "preview";
  const showPreview = markdown && (markdownView === "split" || markdownView === "preview");
  const richVisible = markdown && markdownView === "edit";
  const sourceVisible = showWrite && !richVisible;
  const numberedLines = useMemo(() => sourceVisible && lineNumbers ? text.split(/\r\n|\r|\n/) : [], [sourceVisible, lineNumbers, text]);

  useEffect(() => {
    const refresh = (event: StorageEvent) => {
      if (event.key === EDITOR_OPTIONS_KEY) setOptions(readEditorOptions());
    };
    const update = (event: Event) => setOptions((event as CustomEvent<EditorOptions>).detail);
    window.addEventListener("storage", refresh);
    window.addEventListener(EDITOR_OPTIONS_CHANGED, update);
    return () => {
      window.removeEventListener("storage", refresh);
      window.removeEventListener(EDITOR_OPTIONS_CHANGED, update);
    };
  }, []);

  const load = useCallback(async () => {
    if (!target) return;
    const request = live?.request;
    if (!request) { setState("unavailable"); return; }
    const current = ++generation.current;
    setState("loading");
    setSaveError(false);
    loaded.current = null;
    try {
      const device = browserProfile().id;
      const url = target.host
        ? hostContentUrl(target.host.area, target.host.path, device)
        : `/api/v1/files/content?id=${encodeURIComponent(target.id!)}`;
      const response = await request(url, { credentials: "same-origin", cache: "no-store" });
      if (current !== generation.current) return;
      if (response.status === 404) { setState("missing"); return; }
      if (!response.ok) { setState("unavailable"); return; }
      const body = await response.arrayBuffer();
      const next = decodeText(body);
      if (current !== generation.current) return;
      if (next === null) { setState("binary"); return; }
      setText(next);
      setSavedText(readOnly ? "" : next);
      setCursor({ line: 1, column: 1 });
      setState("ready");
    } catch (error) {
      if (current !== generation.current) return;
      setState(error instanceof Error && error.message === "limit" ? "limit" : "unavailable");
    }
  }, [live, target, readOnly]);

  useEffect(() => {
    if (!target || draft || target === justCreated.current) return;
    void load();
    return () => { generation.current++; };
  }, [load, target]);

  useEffect(() => updateTab(id, { target, dirty, saving }), [id, target, dirty, saving, updateTab]);

  async function createDocument(parent: string, filename: string) {
    if (!live || saving) return;
    if (new TextEncoder().encode(text).length > MAX_EDIT_BYTES) {
      setCreateError(t("files.limit"));
      return;
    }
    setSaving(true);
    setCreateError(undefined);
    let created = false;
    try {
      const params = new URLSearchParams({ parent, name: filename, directory: "false" });
      const response = await live.request(`/api/v1/files?${params}`, {
        method: "POST", credentials: "same-origin", headers: { "Content-Type": "application/octet-stream" }, body: text
      });
      if (!response.ok) {
        setCreateError(t(response.status === 409 ? "editor.nameTaken" : response.status === 413 ? "files.limit" : "editor.saveFailed"));
        return;
      }
      created = true;
      // The gateway acknowledges creation with 204. Resolve the new file's ID
      // before enabling subsequent saves. Never overwrite a same-name conflict.
      const query = new URLSearchParams({ parent, q: filename, limit: "1000", offset: "0" });
      const listing = await live.request(`/api/v1/files?${query}`, { credentials: "same-origin", cache: "no-store" });
      if (!listing.ok) throw new Error("unavailable");
      const entries: unknown = await listing.json();
      const file = Array.isArray(entries) && entries.find(item => item?.name === filename && item.directory === false);
      if (!file || typeof file.id !== "string" || !/^[a-zA-Z0-9._-]{1,255}$/.test(file.id)) throw new Error("missing");
      const next = { id: file.id, name: filename };
      justCreated.current = next;
      setTarget(next);
      setSavedText(text);
      setPicker(null);
    } catch {
      setCreateError(t(created ? "editor.created" : "editor.saveFailed"));
    } finally {
      setSaving(false);
    }
  }

  // Load the rich surface once per file (or when returning from preview). Never
  // while typing: resetting innerHTML would move the caret.
  useEffect(() => {
    const element = rich.current;
    if (!element || !richVisible || state !== "ready") return;
    if (loaded.current === element) return;
    element.innerHTML = markdownToHtml(text);
    loaded.current = element;
  }, [richVisible, state, text]);

  useEffect(() => {
    if (!active || state !== "ready" || focusedOnce.current) return;
    const surface = area.current ?? rich.current;
    if (surface) {
      surface.focus({ preventScroll: true });
      focusedOnce.current = true;
    }
  }, [active, state, sourceVisible, richVisible]);

  useEffect(() => {
    if (gutter.current && area.current) gutter.current.scrollTop = area.current.scrollTop;
  }, [numberedLines, wrap]);

  const save = useCallback(async () => {
    const request = live?.request;
    if (readOnly || saving || state !== "ready") return;
    if (!target) { setCreateError(undefined); setPicker("save"); return; }
    if (!request || !dirty) return;
    setSaving(true);
    setSaveError(false);
    try {
      if (target.host) {
        await writeHostFile(request, target.host.path, text, browserProfile().id, new AbortController().signal, target.host.area);
      } else {
        const response = await request(`/api/v1/files/content?id=${encodeURIComponent(target.id!)}`, {
          method: "PUT",
          headers: { "Content-Type": "application/octet-stream" },
          body: text
        });
        if (!response.ok) throw new Error("save");
      }
      setSavedText(text);
    } catch {
      setSaveError(true);
    } finally {
      setSaving(false);
    }
  }, [live, readOnly, saving, target, text, state, dirty]);

  const saveAs = () => {
    if (readOnly || saving || state !== "ready") return;
    setCreateError(undefined);
    setPicker("save");
  };

  const syncRich = useCallback(() => {
    const element = rich.current;
    if (!element || readOnly) return;
    setText(htmlToMarkdown(element));
  }, [readOnly]);

  const cannotSave = readOnly || (!!target && !dirty) || saving || state !== "ready";
  const fileMenu = { id: "editor-file", label: t("editor.menu.file") };
  const editMenu = { id: "editor-edit", label: t("editor.menu.edit") };
  const viewMenu = { id: "editor-view", label: t("editor.menu.view") };
  const displayModes = ["edit", "source", "split", "preview"] as const;
  const needsEditableSurface = readOnly || state !== "ready" || !showWrite;

  function reload() {
    if (dirty) setReloadConfirm(true);
    else void load();
  }

  function editCommand(command: "undo" | "redo" | "selectAll") {
    if (command === "selectAll" && rich.current) {
      rich.current.focus();
      const range = document.createRange();
      range.selectNodeContents(rich.current);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    } else if (area.current) {
      area.current.focus();
      if (command === "selectAll") area.current.select();
      else document.execCommand(command);
    } else {
      exec(command);
    }
  }

  function openEditorContextMenu(event: ReactMouseEvent<HTMLElement>, target: "rich" | "source" | "preview") {
    event.preventDefault();
    event.stopPropagation();
    if (target === "source" && area.current) {
      const start = area.current.selectionStart ?? 0;
      const end = area.current.selectionEnd ?? 0;
      setContextTarget({ target, selected: text.slice(start, end), start, end });
    } else if (target === "rich" && rich.current) {
      const selection = window.getSelection();
      const inside = !!selection?.rangeCount && rich.current.contains(selection.getRangeAt(0).commonAncestorContainer);
      if (inside && selection?.rangeCount) savedRange.current = selection.getRangeAt(0).cloneRange();
      setContextTarget({ target, selected: inside ? selection?.toString() ?? "" : "", start: 0, end: 0 });
    } else {
      setContextTarget({ target, selected: window.getSelection()?.toString() ?? "", start: 0, end: 0 });
    }
    contextMenu.onContextMenu(event);
  }

  async function copyEditorSelection() {
    const selected = contextTarget?.selected || (contextTarget?.target === "source" && area.current
      ? text.slice(area.current.selectionStart ?? 0, area.current.selectionEnd ?? 0)
      : window.getSelection()?.toString() ?? "");
    if (!selected) return;
    await writeClipboardText(selected);
  }

  async function cutEditorSelection() {
    if (readOnly || !contextTarget?.selected) return;
    if (!await writeClipboardText(contextTarget.selected)) return;
    if (contextTarget.target === "source") {
      const start = contextTarget.start;
      const end = contextTarget.end;
      const next = text.slice(0, start) + text.slice(end);
      setText(next);
      requestAnimationFrame(() => {
        const element = area.current;
        if (!element) return;
        element.focus();
        element.setSelectionRange(start, start);
        updateCursor();
      });
    } else if (contextTarget.target === "rich") {
      focusRich(savedRange.current);
      document.execCommand("delete");
      syncRich();
      updateFormat();
    }
  }

  async function pasteEditorClipboard() {
    if (readOnly || state !== "ready" || !contextTarget) return;
    const clip = await readClipboardText();
    if (clip === null || clip.length === 0) return;
    if (contextTarget.target === "source") {
      const start = contextTarget.start;
      const end = contextTarget.end;
      const next = text.slice(0, start) + clip + text.slice(end);
      setText(next);
      const caret = start + clip.length;
      requestAnimationFrame(() => {
        const element = area.current;
        if (!element) return;
        element.focus();
        element.setSelectionRange(caret, caret);
        updateCursor();
      });
    } else if (contextTarget.target === "rich") {
      focusRich(savedRange.current);
      if (!document.execCommand("insertText", false, clip)) {
        insertNode(document.createTextNode(clip));
      } else {
        syncRich();
        updateFormat();
      }
    }
  }

  function selectAllEditor() {
    if (contextTarget?.target === "source" && area.current) {
      area.current.focus();
      area.current.select();
      updateCursor();
    } else if (contextTarget?.target === "preview" && preview.current) {
      const range = document.createRange();
      range.selectNodeContents(preview.current);
      const selection = window.getSelection();
      selection?.removeAllRanges();
      selection?.addRange(range);
    } else {
      editCommand("selectAll");
    }
  }

  function contextHistory(command: "undo" | "redo") {
    if (contextTarget?.target === "rich" || !area.current) {
      exec(command);
      return;
    }
    const element = area.current;
    element.focus();
    document.execCommand(command);
    const value = element.value;
    if (value !== text) setText(value);
    updateCursor();
  }

  useRegisterTopbarActions([
    { id: "new", menu: fileMenu, label: t("editor.newTab"), onSelect: () => openTab() },
    { id: "new-window", menu: fileMenu, label: t("editor.newWindow"), onSelect: newWindow },
    { id: "open", menu: fileMenu, label: t("editor.openFile"), disabled: saving, onSelect: () => setPicker("open") },
    { id: "save", menu: fileMenu, label: t("editor.save"), disabled: cannotSave, onSelect: () => void save() },
    { id: "save-as", menu: fileMenu, label: t("editor.saveAs"), disabled: readOnly || saving || state !== "ready", onSelect: saveAs },
    { id: "reload", menu: fileMenu, label: t("editor.reload"), disabled: !target || state === "loading" || saving, onSelect: reload },
    { id: "close-tab", menu: fileMenu, label: t("editor.closeCurrentTab"), disabled: saving, onSelect: closeCurrentTab },
    { id: "undo", menu: editMenu, label: t("editor.format.undo"), disabled: needsEditableSurface, onSelect: () => editCommand("undo") },
    { id: "redo", menu: editMenu, label: t("editor.format.redo"), disabled: needsEditableSurface, onSelect: () => editCommand("redo") },
    { id: "select-all", menu: editMenu, label: t("editor.selectAll"), disabled: state !== "ready" || !showWrite, onSelect: () => editCommand("selectAll") },
    ...(markdown ? displayModes.map(value => ({
      id: value, menu: viewMenu, label: t(`editor.mode.${value}`),
      selection: { role: "menuitemradio" as const, checked: markdownView === value },
      onSelect: () => updateOptions({ markdownView: value })
    })) : []),
    { id: "line-numbers", menu: viewMenu, label: t("editor.lineNumbers"), disabled: !sourceVisible,
      selection: { role: "menuitemcheckbox", checked: lineNumbers }, onSelect: () => updateOptions({ lineNumbers: !lineNumbers }) },
    { id: "wrap", menu: viewMenu, label: t("editor.wrap"), disabled: !sourceVisible,
      selection: { role: "menuitemcheckbox", checked: wrap }, onSelect: () => updateOptions({ wrap: !wrap }) },
    { id: "spell-check", menu: viewMenu, label: t("editor.spellCheck"), disabled: !showWrite,
      selection: { role: "menuitemcheckbox", checked: spellCheck }, onSelect: () => updateOptions({ spellCheck: !spellCheck }) }
  ]);

  const updateFormat = useCallback(() => {
    const element = rich.current;
    const selection = window.getSelection();
    if (!element || !selection?.rangeCount || !element.contains(selection.getRangeAt(0).commonAncestorContainer)) return;
    formatRange.current = selection.getRangeAt(0).cloneRange();
    if (!element.contains(document.activeElement)) return;
    setFormat({
      bold: document.queryCommandState("bold"),
      italic: document.queryCommandState("italic"),
      strike: document.queryCommandState("strikeThrough"),
      list: document.queryCommandState("insertUnorderedList"),
      ordered: document.queryCommandState("insertOrderedList")
    });
    const value = String(document.queryCommandValue("formatBlock") ?? "").toLowerCase();
    setBlock(isBlockFormat(value) ? value : "p");
  }, []);

  useEffect(() => {
    document.addEventListener("selectionchange", updateFormat);
    return () => document.removeEventListener("selectionchange", updateFormat);
  }, [updateFormat]);

  useEffect(() => {
    if (!moreOpen) return;
    const down = (event: globalThis.PointerEvent) => {
      if (moreRef.current?.contains(event.target as Node)) return;
      setMoreOpen(false);
    };
    const key = (event: globalThis.KeyboardEvent) => { if (event.key === "Escape") setMoreOpen(false); };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("pointerdown", down, true);
      window.removeEventListener("keydown", key);
    };
  }, [moreOpen]);

  function focusRich(range?: Range | null) {
    const element = rich.current;
    if (!element) return;
    const selection = window.getSelection();
    const inside = !!selection?.rangeCount && element.contains(selection.getRangeAt(0).commonAncestorContainer);
    element.focus();
    const restore = range === undefined && !inside ? formatRange.current : range;
    if (restore && element.contains(restore.commonAncestorContainer)) {
      selection?.removeAllRanges();
      selection?.addRange(restore);
    }
  }

  const exec = (command: string, value?: string) => {
    if (readOnly || !rich.current) return;
    focusRich();
    document.execCommand(command, false, value);
    syncRich();
    updateFormat();
  };

  const setBlockFormat = (next: BlockFormat) => {
    exec("formatBlock", next);
    setBlock(next);
  };

  /** Replaces the current range with a constructed node (never HTML text). */
  const insertNode = (node: Node, select = false) => {
    const selection = window.getSelection();
    const range = selection?.rangeCount ? selection.getRangeAt(0) : null;
    if (!range || !rich.current?.contains(range.commonAncestorContainer)) return false;
    range.deleteContents();
    range.insertNode(node);
    if (select) range.selectNode(node);
    else {
      range.setStartAfter(node);
      range.collapse(true);
    }
    selection?.removeAllRanges();
    selection?.addRange(range);
    rich.current?.focus();
    syncRich();
    return true;
  };

  const insertInlineCode = () => {
    const selected = window.getSelection()?.toString() ?? "";
    const code = document.createElement("code");
    code.textContent = selected || "code";
    insertNode(code);
  };

  const openLink = () => {
    const selection = window.getSelection();
    savedRange.current = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
    const anchor = selection?.anchorNode;
    const parent = anchor instanceof Element ? anchor : anchor?.parentElement;
    const link = parent?.closest("a[href]");
    const existing = link && rich.current?.contains(link) ? link : null;
    setEditingLink(Boolean(existing));
    if (existing && savedRange.current?.collapsed) savedRange.current.selectNodeContents(existing);
    setLinkValue(existing?.getAttribute("href") ?? "https://");
    setImageOpen(false);
    setLinkOpen(true);
  };

  const applyLink = () => {
    if (!linkOpen) return;
    const url = linkValue.trim();
    const valid = /^(?:https?:\/\/|mailto:)/i.test(url);
    rich.current?.focus();
    if (valid) {
      const selection = window.getSelection();
      if (savedRange.current && selection) {
        selection.removeAllRanges();
        selection.addRange(savedRange.current);
      }
      if (selection && !selection.isCollapsed) document.execCommand("createLink", false, url);
      else {
        // Insert the address as text and let the editor command turn the
        // selected text into a link; no DOM attribute is written from input.
        const text = document.createTextNode(url);
        if (insertNode(text, true)) document.execCommand("createLink", false, url);
      }
      syncRich();
    }
    if (valid) setLinkOpen(false);
  };

  const removeLink = () => {
    focusRich(savedRange.current);
    document.execCommand("unlink");
    syncRich();
    setLinkOpen(false);
  };

  const insertTask = () => {
    focusRich();
    document.execCommand("insertHTML", false, '<div data-task="true" class="md-task-line"><input type="checkbox"> Task</div>');
    syncRich();
  };

  const insertTable = () => {
    focusRich();
    document.execCommand("insertHTML", false,
      "<table><thead><tr><th>Column</th><th>Column</th><th>Column</th></tr></thead>" +
      "<tbody><tr><td></td><td></td><td></td></tr><tr><td></td><td></td><td></td></tr></tbody></table><p><br></p>");
    syncRich();
  };

  const insertCodeBlock = () => {
    focusRich();
    document.execCommand("insertHTML", false, "<pre><code>code</code></pre><p><br></p>");
    syncRich();
  };

  const openImage = () => {
    const selection = window.getSelection();
    savedRange.current = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
    setImageValue("https://");
    setImageAlt("");
    setLinkOpen(false);
    setImageOpen(true);
  };

  const applyImage = () => {
    if (!imageOpen) return;
    const url = safeImageUrl(imageValue);
    rich.current?.focus();
    if (url) {
      const selection = window.getSelection();
      if (savedRange.current && selection) {
        selection.removeAllRanges();
        selection.addRange(savedRange.current);
      }
      const image = document.createElement("img");
      image.src = url;
      image.alt = imageAlt;
      insertNode(image);
    }
    setImageOpen(false);
  };

  /** The block around the caret, for markdown-style autoformatting. */
  const richBlock = () => {
    const selection = window.getSelection();
    const anchor = selection?.anchorNode;
    if (!anchor || !rich.current?.contains(anchor)) return null;
    const element = anchor.nodeType === Node.TEXT_NODE ? anchor.parentElement : anchor as HTMLElement;
    const block = element?.closest<HTMLElement>("p,div,h1,h2,h3,h4,h5,h6,li,blockquote,pre");
    if (!block || !rich.current.contains(block)) return null;
    return { block, selection };
  };

  /** Turn a line that only contains `#`, `-`, `1.`, `>` or ``` into a block. */
  const applyBlockPrefix = (prefix: string) => {
    const current = richBlock();
    if (!current?.selection?.isCollapsed) return false;
    const block = current.block;
    if (block.tagName === "LI" || block.tagName === "PRE") return false;
    if (block === rich.current && block.children.length > 0) return false;
    if ((block.textContent ?? "").trim() !== prefix) return false;
    const range = document.createRange();
    range.selectNodeContents(block);
    current.selection.removeAllRanges();
    current.selection.addRange(range);
    document.execCommand("delete");
    if (prefix === "-" || prefix === "*") document.execCommand("insertUnorderedList");
    else if (prefix === "1.") document.execCommand("insertOrderedList");
    else if (prefix === ">") document.execCommand("formatBlock", false, "blockquote");
    else if (/^#{1,6}$/.test(prefix)) document.execCommand("formatBlock", false, `h${prefix.length}`);
    else if (prefix === "```") document.execCommand("formatBlock", false, "pre");
    syncRich();
    updateFormat();
    return true;
  };

  const onRichClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const input = (event.target as HTMLElement).closest('input[type="checkbox"]') as HTMLInputElement | null;
    if (!input) return;
    if (readOnly) event.preventDefault();
    else syncRich();
  };

  const onRichPaste = (event: ReactClipboardEvent<HTMLDivElement>) => {
    // Paste as plain text: never inject foreign HTML into the document.
    event.preventDefault();
    if (readOnly) return;
    const textValue = event.clipboardData.getData("text/plain");
    if (textValue) {
      document.execCommand("insertText", false, textValue);
      syncRich();
    }
  };

  function applyInlineShortcut() {
    const selection = window.getSelection();
    const node = selection?.anchorNode;
    if (!selection?.isCollapsed || !(node instanceof Text) ||
        !rich.current?.contains(node) || node.parentElement?.closest("code, pre, a")) return false;
    const end = selection.anchorOffset;
    const before = node.data.slice(0, end);
    const match = /(?:^|\s)(\*\*([^*\n]+)\*\*|~~([^~\n]+)~~|\*([^*\n]+)\*|`([^`\n]+)`)$/.exec(before);
    if (!match) return false;
    const tag = match[2] ? "strong" : match[3] ? "del" : match[4] ? "em" : "code";
    const inline = document.createElement(tag);
    inline.textContent = match[2] ?? match[3] ?? match[4] ?? match[5] ?? "";
    const previous = selection.getRangeAt(0).cloneRange();
    const range = document.createRange();
    range.setStart(node, end - match[1]!.length);
    range.setEnd(node, end);
    selection.removeAllRanges();
    selection.addRange(range);
    if (!document.execCommand("insertHTML", false, inline.outerHTML + "&nbsp;")) {
      selection.removeAllRanges();
      selection.addRange(previous);
      return false;
    }
    syncRich();
    updateFormat();
    return true;
  }

  const onRichKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (readOnly || event.nativeEvent.isComposing) return;
    const shortcut = event.metaKey || event.ctrlKey;
    if (shortcut && event.key.toLowerCase() === "k") {
      event.preventDefault();
      event.stopPropagation();
      openLink();
      return;
    }
    if (shortcut || event.altKey) return;
    const current = richBlock();
    const code = current?.block.closest("pre");
    if (code && (event.key === "Enter" || event.key === "Tab" && !event.shiftKey)) {
      event.preventDefault();
      if (event.key === "Enter" && event.shiftKey) {
        const paragraph = document.createElement("p");
        paragraph.append(document.createElement("br"));
        code.after(paragraph);
        const range = document.createRange();
        range.setStart(paragraph, 0);
        range.collapse(true);
        focusRich(range);
      } else {
        document.execCommand("insertText", false, event.key === "Tab" ? "  " : "\n");
      }
      syncRich();
      return;
    }
    if (event.key !== " " || !current?.selection?.isCollapsed) return;
    if (applyInlineShortcut()) { event.preventDefault(); return; }
    const prefix = current.block.textContent ?? "";
    if (/^(?:```|#{1,6}|>|1\.|[-*])$/.test(prefix) && applyBlockPrefix(prefix)) event.preventDefault();
  };

  const updateCursor = () => {
    const element = area.current;
    if (!element) return;
    const before = element.value.slice(0, element.selectionStart);
    const lines = before.split("\n");
    setCursor({ line: lines.length, column: (lines.at(-1)?.length ?? 0) + 1 });
  };

  const status = state === "loading"
    ? t("editor.loading")
    : state !== "ready" ? t("editor.errorTitle")
    : saving ? t("editor.saving")
    : saveError
      ? t("editor.saveFailed")
      : readOnly ? t("editor.readOnly")
      : dirty
        ? t("editor.dirty")
        : target ? t("editor.saved") : t("editor.untitled");

  const header = <header className={`editor__bar${topbarHost ? " editor__bar--hosted" : ""}`}>
      <div className="editor__identity">
        <span className="editor__glyph" aria-hidden="true"><DocumentIcon /></span>
        <span className="editor__titles">
          <strong title={name}>{name}</strong>
          <small>{markdown ? t("editor.markdown") : t("editor.plain")}{readOnly ? ` · ${t("editor.readOnly")}` : dirty ? ` · ${t("editor.dirty")}` : target ? ` · ${t("editor.saved")}` : ""}</small>
        </span>
      </div>
    </header>;
  const fileActions = <div className="editor__actions" role="group" aria-label={t("editor.documentActions")}>
    <IconButton size="sm" variant="ghost" label={t("editor.openFile")} title={t("editor.openFile")}
      onClick={() => setPicker("open")} disabled={saving}><FolderIcon /></IconButton>
    {target ? <IconButton size="sm" variant="ghost" label={t("editor.reload")} title={t("editor.reload")}
      onClick={reload} disabled={state === "loading" || saving}>
      <RefreshIcon />
    </IconButton> : null}
    <Button size="sm" variant="ghost" onClick={saveAs} disabled={saving || state !== "ready"}>{t("editor.saveAs")}</Button>
    <Button size="sm" variant="primary" onClick={() => void save()} loading={saving} disabled={cannotSave}>
      {t("editor.save")}
    </Button>
  </div>;
  const tool = (icon: EditorTool, label: string, action: () => void, active?: boolean) => <Button
    className="editor__tool" variant="ghost" size="sm" aria-label={label} title={label} aria-pressed={active}
    disabled={readOnly} onMouseDown={event => event.preventDefault()} onClick={action}>
    <EditorToolIcon tool={icon} />
  </Button>;
  const moreItem = (icon: EditorTool, label: string, action: () => void) => <button
    type="button" role="menuitem" className="editor__more-item" onMouseDown={event => event.preventDefault()}
    onClick={() => { setMoreOpen(false); action(); }}>
    <EditorToolIcon tool={icon} /> <span>{label}</span>
  </button>;

  const contextItems: ContextMenuEntry[] = !contextTarget ? [] : [
    { id: "undo", label: t("editor.format.undo"), icon: <UndoIcon />, shortcut: t("context.shortcut.undo"), disabled: readOnly || state !== "ready" || contextTarget.target === "preview", onSelect: () => contextHistory("undo") },
    { id: "redo", label: t("editor.format.redo"), icon: <RedoIcon />, shortcut: t("context.shortcut.redo"), disabled: readOnly || state !== "ready" || contextTarget.target === "preview", onSelect: () => contextHistory("redo") },
    "separator",
    { id: "cut", label: t("context.cut"), icon: <CutIcon />, shortcut: t("context.shortcut.cut"), disabled: readOnly || !contextTarget.selected || contextTarget.target === "preview", onSelect: () => void cutEditorSelection() },
    { id: "copy", label: t("context.copy"), icon: <CopyIcon />, shortcut: t("context.shortcut.copy"), disabled: !contextTarget.selected, onSelect: () => void copyEditorSelection() },
    { id: "paste", label: t("context.paste"), icon: <PasteIcon />, shortcut: t("context.shortcut.paste"), disabled: readOnly || state !== "ready" || contextTarget.target === "preview", onSelect: () => void pasteEditorClipboard() },
    "separator",
    { id: "select-all", label: t("editor.selectAll"), icon: <SelectAllIcon />, shortcut: t("context.shortcut.selectAll"), disabled: state !== "ready", onSelect: () => selectAllEditor() },
    "separator",
    { id: "save", label: t("editor.save"), icon: <CheckIcon />, shortcut: t("context.shortcut.save"), disabled: cannotSave, onSelect: () => void save() }
  ];

  return <section className="editor" aria-label={t("editor.title")} onKeyDown={event => {
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      if (event.shiftKey) saveAs();
      else void save();
    }
    if (event.key.toLowerCase() === "o") {
      event.preventDefault();
      event.stopPropagation();
      if (!saving && !picker && !reloadConfirm) setPicker("open");
    }
  }}>
    {active ? (topbarHost ? createPortal(header, topbarHost) : header) : null}

    <div className="editor__view">
      <div className="editor__view-modes">
        {!target ? <RumahlCheckbox label={t("editor.markdown")} size="sm" checked={draftMarkdown}
          onChange={event => setDraftMarkdown(event.target.checked)} /> : null}
        {markdown ? <RumahlSelect size="sm" label={t("editor.modeLabel")} value={markdownView}
          options={displayModes.map(value => ({ value, label: t(`editor.mode.${value}`) }))}
          onChange={value => updateOptions({ markdownView: value as MarkdownView })} /> : null}
        <IconButton size="sm" variant="ghost" label={t("editor.options")} title={t("editor.options")}
          active={optionsOpen} aria-expanded={optionsOpen}
          onClick={() => setOptionsOpen(value => !value)}><SlidersIcon aria-hidden="true" /></IconButton>
      </div>
      {fileActions}
    </div>
    {optionsOpen ? <div className="editor__options" role="group" aria-label={t("editor.options")}>
      <RumahlCheckbox size="sm" label={t("editor.lineNumbers")} checked={lineNumbers}
        onChange={event => updateOptions({ lineNumbers: event.target.checked })} />
      <RumahlCheckbox size="sm" label={t("editor.wrap")} checked={wrap}
        onChange={event => updateOptions({ wrap: event.target.checked })} />
      <RumahlCheckbox size="sm" label={t("editor.spellCheck")} checked={spellCheck}
        onChange={event => updateOptions({ spellCheck: event.target.checked })} />
      {markdown && !sourceVisible ? <span className="editor__option-note">{t("editor.sourceOptions")}</span> : null}
    </div> : null}
    {richVisible && state === "ready" ? <div className="editor__format" role="toolbar" aria-label={t("editor.format")}>
      <div className="editor__format-group" role="group" aria-label={t("editor.history")}>
        {tool("undo", t("editor.format.undo"), () => exec("undo"))}
        {tool("redo", t("editor.format.redo"), () => exec("redo"))}
      </div>
      <span className="editor__tool-sep" aria-hidden="true" />
      <RumahlSelect size="sm" label={t("editor.format.block")} value={block} disabled={readOnly}
        onChange={value => { if (isBlockFormat(value)) setBlockFormat(value); }}
        options={BLOCK_FORMATS.map(value => ({
          value,
          label: t(value === "p" ? "editor.format.paragraph" :
            value === "blockquote" ? "editor.format.quoteBlock" : value === "pre" ? "editor.format.codeblock" : `editor.format.${value}`)
        }))} />
      <span className="editor__tool-sep" aria-hidden="true" />
      <div className="editor__format-group" role="group" aria-label={t("editor.format.textGroup")}>
        {tool("bold", t("editor.format.bold"), () => exec("bold"), format.bold)}
        {tool("italic", t("editor.format.italic"), () => exec("italic"), format.italic)}
        {tool("strike", t("editor.format.strike"), () => exec("strikeThrough"), format.strike)}
        {tool("link", t("editor.format.link"), openLink)}
        {tool("code", t("editor.format.code"), insertInlineCode)}
      </div>
      <span className="editor__tool-sep" aria-hidden="true" />
      <div className="editor__format-group" role="group" aria-label={t("editor.format.blockGroup")}>
        {tool("list", t("editor.format.list"), () => exec("insertUnorderedList"), format.list)}
        {tool("numbered", t("editor.format.numbered"), () => exec("insertOrderedList"), format.ordered)}
        {tool("task", t("editor.format.task"), insertTask)}
      </div>
      <div className="editor__more" ref={moreRef}>
        <Button className="editor__tool editor__more-button" variant="ghost" size="sm"
          aria-label={t("editor.format.more")} aria-haspopup="menu"
          aria-expanded={moreOpen} disabled={readOnly} onMouseDown={event => event.preventDefault()}
          onClick={() => setMoreOpen(open => !open)}><span aria-hidden="true">⋯</span></Button>
        {moreOpen ? <div className="editor__more-menu" role="menu">
          {moreItem("rule", t("editor.format.rule"), () => exec("insertHorizontalRule"))}
          {moreItem("table", t("editor.format.table"), insertTable)}
          {moreItem("image", t("editor.format.image"), openImage)}
          {moreItem("codeblock", t("editor.format.codeblock"), insertCodeBlock)}
        </div> : null}
      </div>
      {linkOpen ? <form className="editor__link" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setLinkOpen(false); } }} onSubmit={(event) => { event.preventDefault(); applyLink(); }}>
        <input
          autoFocus
          type="url"
          value={linkValue}
          aria-label={t("editor.linkUrl")}
          onChange={(event) => setLinkValue(event.target.value)}
          onKeyDown={(event) => { if (event.key === "Escape") setLinkOpen(false); }}
        />
        <Button size="sm" variant="primary" type="submit">{t("editor.linkApply")}</Button>
        {editingLink ? <Button size="sm" variant="ghost" type="button" onClick={removeLink}>{t("editor.linkRemove")}</Button> : null}
        <Button size="sm" variant="ghost" type="button" onClick={() => setLinkOpen(false)}>{t("editor.linkCancel")}</Button>
      </form> : null}
      {imageOpen ? <form className="editor__link" onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); setImageOpen(false); } }} onSubmit={(event) => { event.preventDefault(); applyImage(); }}>
        <input
          autoFocus
          type="url"
          value={imageValue}
          aria-label={t("editor.imageUrl")}
          onChange={(event) => setImageValue(event.target.value)}
          onKeyDown={(event) => { if (event.key === "Escape") setImageOpen(false); }}
        />
        <Button size="sm" variant="primary" type="submit">{t("editor.imageApply")}</Button>
        <input type="text" value={imageAlt} aria-label={t("editor.imageAlt")} placeholder={t("editor.imageAlt")}
          onChange={event => setImageAlt(event.target.value)} />
        <Button size="sm" variant="ghost" type="button" onClick={() => setImageOpen(false)}>{t("editor.imageCancel")}</Button>
      </form> : null}
    </div> : null}

    {state === "ready" ? <div className={`editor__panes${showPreview && showWrite ? " is-split" : ""}`}>
      {showWrite ? <div className="editor__pane editor__pane--write">
        {showPreview ? <div className="editor__pane-label">{t("editor.mode.source")}</div> : null}
        {richVisible ? <div
          key="visual"
          ref={rich}
          className="editor__rich markdown"
          contentEditable={!readOnly}
          suppressContentEditableWarning
          role="textbox"
          aria-multiline="true"
          aria-readonly={readOnly}
          aria-label={t("editor.textArea", { name })}
          data-placeholder={t("editor.placeholder")}
          onInput={syncRich}
          onClick={onRichClick}
          onContextMenu={event => openEditorContextMenu(event, "rich")}
          onPaste={onRichPaste}
          onKeyDown={onRichKeyDown}
          spellCheck={spellCheck}
          onDrop={event => event.preventDefault()}
        /> : <div key="source" className="editor__source" data-numbered={lineNumbers}>
          {lineNumbers ? <div ref={gutter} aria-hidden="true"
            className={`editor__gutter editor__source-text${wrap ? " is-wrapped" : ""}`}>
            {numberedLines.map((line, index) => <div className="editor__gutter-line" key={index} data-current={cursor.line === index + 1}>
              <span>{index + 1}</span>{wrap ? line || "\u00a0" : "\u00a0"}
            </div>)}
          </div> : null}
          <textarea
            ref={area}
            placeholder={t("editor.placeholder")}
            className={`editor__area editor__source-text${wrap ? " is-wrapped" : ""}`}
            value={text}
            onChange={(event) => { setText(event.target.value); updateCursor(); }}
            onSelect={updateCursor}
            onClick={updateCursor}
            onContextMenu={event => openEditorContextMenu(event, "source")}
            onScroll={event => { if (gutter.current) gutter.current.scrollTop = event.currentTarget.scrollTop; }}
            wrap={wrap ? "soft" : "off"}
            spellCheck={spellCheck}
            autoCapitalize="off"
            autoCorrect="off"
            autoComplete="off"
            readOnly={readOnly}
            aria-label={t("editor.textArea", { name })}
          />
        </div>}
      </div> : null}
      {showPreview ? <div className="editor__pane editor__pane--preview">
        {showWrite ? <div className="editor__pane-label">{t("editor.mode.preview")}</div> : null}
        <div className="editor__paper-scroll" ref={preview} onContextMenu={event => openEditorContextMenu(event, "preview")}>
          <article className="editor__sheet">
            <MarkdownDocument source={text} />
          </article>
        </div>
      </div> : null}
    </div> : <div className="editor__state" role="status">
      <h2>{state === "loading" ? t("editor.loading") : t("editor.errorTitle")}</h2>
      <p>{state === "loading" ? t("editor.loadingHelp") : state === "missing" ? t("editor.error.missing") : state === "binary" ? t("editor.error.binary") : state === "limit" ? t("editor.error.limit") : t("editor.error.unavailable")}</p>
      {state !== "loading" ? <Button size="sm" onClick={() => void load()}>{t("editor.reload")}</Button> : null}
    </div>}

    <footer className="editor__status">
      {!sourceVisible ? <>
        <span>{t("editor.words", { count: words })}</span>
        <span>{t("editor.characters", { count: text.length })}</span>
      </> : <>
        <span>{t("editor.lines", { line: cursor.line, column: cursor.column })}</span>
        <span>{t("editor.characters", { count: text.length })}</span>
      </>}
      <span className="editor__save-state" data-state={saveError ? "error" : saving ? "saving" : dirty ? "dirty" : "saved"} aria-live="polite">{status}</span>
      <span className="editor__path" title={target?.host?.path ?? name}>{target?.host ? target.host.path : target ? t("editor.personal") : ""}</span>
    </footer>
    {picker === "save" ? <ExplorerDialog mode="save" application={t("editor.title")} title={t("editor.saveAs")}
      defaultName={defaultSaveName} busy={saving} error={createError}
      onClose={() => setPicker(null)} onSave={(parent, filename) => void createDocument(parent, filename)} /> : null}
    {picker === "open" ? <ExplorerDialog mode="open" application={t("editor.title")} title={t("editor.openFile")}
      filter={{ label: t("files.filter.all"), extensions: [] }}
      error={openError} onClose={() => { setOpenError(undefined); setPicker(null); }} onOpen={item => {
        const file = { id: item.key, name: item.name };
        const result = resolveFile(file);
        if ("error" in result) { setOpenError(fileOpenMessage(result.error, t)); return; }
        setOpenError(undefined);
        setPicker(null);
        if (result.program !== "text") { open(result.path); return; }
        openTab(file);
      }} /> : null}
    <RumahlDialog open={reloadConfirm} onClose={() => setReloadConfirm(false)}
      title={t("editor.reloadConfirm")} description={t("editor.reloadConfirmHelp")} application={t("editor.title")}
      confirmLabel={t("editor.reload")} cancelLabel={t("editor.keepEditing")} destructive
      onConfirm={() => { setReloadConfirm(false); void load(); }} />
    <ContextMenu open={contextMenu.open} x={contextMenu.x} y={contextMenu.y}
      onClose={() => { contextMenu.close(); setContextTarget(null); }}
      items={contextItems} label={t("editor.contextMenu")} />
  </section>;
}
