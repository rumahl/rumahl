import { useCallback, useEffect, useMemo, useRef, useState, type ClipboardEvent as ReactClipboardEvent, type KeyboardEvent, type MouseEvent as ReactMouseEvent } from "react";
import { Button } from "../../components/Button";
import { createPortal } from "react-dom";
import { RumahlButtonGroup, RumahlDialog } from "@rumahl/ui/components";
import { DocumentIcon, RefreshIcon } from "../../icons";
import { useAppTopbarHost } from "../../components/ProtectedWindow";
import { useRegisterTopbarActions } from "../../shell/TopbarActions";
import { EditorToolIcon, type EditorTool } from "./EditorToolIcon";
import { useI18n } from "../../i18n";
import { browserProfile } from "../../preferences/storage";
import { useWindowLocation } from "../../routing/window-location";
import { useShell } from "../../shell/ShellContext";
import { hostContentUrl, writeHostFile } from "../fsClient";
import { fileOpenMessage, useFileOpener } from "../files/openFile";
import { ExplorerDialog } from "../files/ExplorerDialog";
import { FolderIcon } from "../files/icons";
import { MarkdownDocument, htmlToMarkdown, isMarkdownFile, markdownToHtml, type MarkdownFont } from "./markdown";
import "./editor.css";

/**
 * Native text editor.
 *
 * Markdown files open in a Word-like rich surface: headings, bold, lists and
 * quotes appear formatted while writing, so the author never types `#`, `**` or
 * `---`. The file stays Markdown on disk; the rich DOM is serialized back on
 * save. Source files use a monospace textarea.
 */
// execCommand fontName wants one family name; the markdown token carries the
// full RUI stack back into the editor and preview on reload.
const FONT_STACKS: Record<MarkdownFont, string> = {
  sans: "Manrope Variable",
  serif: "Georgia",
  mono: "Menlo",
  display: "Manrope Variable"
};
const MAX_EDIT_BYTES = 2 * 1024 * 1024;
const textDecoder = new TextDecoder("utf-8", { fatal: true });
type EditorMode = "edit" | "split" | "preview";
type BlockFormat = "p" | "h1" | "h2" | "h3" | "blockquote";

interface EditorTarget {
  name: string;
  id?: string;
  host?: { area: "apps" | "system" | "home"; path: string };
}

interface OpenRequest {
  file: EditorTarget;
  // The shell navigates before asking for confirmation. The picker navigates after it.
  returnTo?: string;
  navigateTo?: string;
}

function readTarget(search: string): EditorTarget | null {
  const params = new URLSearchParams(search);
  const name = params.get("name")?.slice(0, 255) ?? "";
  const id = params.get("id");
  if (id && /^[a-zA-Z0-9._-]{1,255}$/.test(id)) return { name: name || id, id };
  const path = params.get("path");
  if (params.get("source") === "host" && path !== null && path.length <= 2048) {
    const raw = params.get("area");
    const area = raw === "system" ? "system" : raw === "home" ? "home" : "apps";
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

export function EditorApp() {
  const location = useWindowLocation() ?? "";
  const { t } = useI18n();
  const { live, open, mode: shellMode } = useShell();
  const resolveFile = useFileOpener();
  const [openError, setOpenError] = useState<string>();
  const lastLocation = useRef(location);
  const topbarHost = useAppTopbarHost();
  const [draftMarkdown, setDraftMarkdown] = useState(false);
  const [target, setTarget] = useState(() => readTarget(location.split("?")[1] ?? ""));
  const [picker, setPicker] = useState<"open" | "save" | null>(null);
  const [pending, setPending] = useState<OpenRequest | null>(null);
  const [createError, setCreateError] = useState<string>();
  const justCreated = useRef<EditorTarget | null>(null);
  const name = target?.name ?? t("editor.untitled");
  const markdown = target ? isMarkdownFile(target.name) : draftMarkdown;
  const defaultSaveName = target ? name : `${t("editor.untitled")}.${draftMarkdown ? "md" : "txt"}`;
  const [state, setState] = useState<LoadState>(target ? "loading" : "ready");
  const [text, setText] = useState("");
  const [savedText, setSavedText] = useState("");
  const [wrap, setWrap] = useState(true);
  const [mode, setMode] = useState<EditorMode>("edit");
  const [block, setBlock] = useState<BlockFormat>("p");
  const [format, setFormat] = useState({ bold: false, italic: false, strike: false });
  const [linkOpen, setLinkOpen] = useState(false);
  const [linkValue, setLinkValue] = useState("https://");
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const [reloadConfirm, setReloadConfirm] = useState(false);
  const [newConfirm, setNewConfirm] = useState(false);
  const [imageOpen, setImageOpen] = useState(false);
  const [imageValue, setImageValue] = useState("https://");
  const [moreOpen, setMoreOpen] = useState(false);
  const [cursor, setCursor] = useState({ line: 1, column: 1 });
  const [fontToken, setFontToken] = useState<MarkdownFont>("serif");
  const [fontSize, setFontSize] = useState("3");
  const [textColor, setTextColor] = useState("#28694c");
  const [highlightColor, setHighlightColor] = useState("#f2d675");
  const formatRange = useRef<Range | null>(null);
  const moreRef = useRef<HTMLDivElement>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const rich = useRef<HTMLDivElement>(null);
  const savedRange = useRef<Range | null>(null);
  const loaded = useRef<string | null>(null);
  const generation = useRef(0);

  // The user's own home is writable; installed apps and the system tree stay
  // read-only, exactly as in the file explorer.
  const readOnly = target?.host !== undefined && target.host.area !== "home";
  const dirty = !readOnly && text !== savedText;
  const words = useMemo(() => (text.trim() ? text.trim().split(/\s+/).length : 0), [text]);
  const showWrite = mode !== "preview";
  const showPreview = markdown && mode !== "edit";
  const richVisible = markdown && showWrite;

  useEffect(() => { setMode("edit"); }, [target?.name, draftMarkdown]);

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
    if (!target || target === justCreated.current) return;
    void load();
    return () => { generation.current++; };
  }, [load, target]);

  function openDocument({ file, navigateTo }: OpenRequest) {
    setPending(null);
    setLinkOpen(false);
    setMode("edit");
    setState("loading");
    setTarget(file);
    if (navigateTo) open(navigateTo);
  }

  function cancelOpen() {
    setPending(null);
    if (pending?.returnTo) {
      // Roll back the window route too, so another click on this file retries it.
      open(pending.returnTo);
    }
  }

  function resetDocument() {
    loaded.current = null;
    justCreated.current = null;
    generation.current += 1;
    setTarget(null);
    setText("");
    setSavedText("");
    setState("ready");
    setPicker(null);
    setPending(null);
    setCreateError(undefined);
    setSaveError(false);
    setReloadConfirm(false);
    setNewConfirm(false);
    setLinkOpen(false);
    setImageOpen(false);
    setMode("edit");
    setBlock("p");
    setFormat({ bold: false, italic: false, strike: false });
    setCursor({ line: 1, column: 1 });
    setDraftMarkdown(true);
    open("/app/editor");
  }

  function newDocument() {
    if (saving) return;
    if (dirty) { setNewConfirm(true); return; }
    resetDocument();
  }

  // The desktop reuses this window. Never replace an unsaved draft just
  // because Files or a desktop shortcut sent another document to the editor.
  useEffect(() => {
    if (saving || location === lastLocation.current) return;
    const returnTo = lastLocation.current;
    lastLocation.current = location;
    const file = readTarget(location.split("?")[1] ?? "");
    if (!file || (file.id && target?.id === file.id)) return;
    if (file.host && file.host.area === target?.host?.area && file.host.path === target.host.path) return;
    setPicker(null);
    setReloadConfirm(false);
    if (dirty) setPending({ file, returnTo });
    else openDocument({ file });
  }, [location, saving, dirty, target]);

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
    const key = `${target?.id ?? target?.name}:${markdown}`;
    if (loaded.current === key && element.childNodes.length) return;
    element.innerHTML = markdownToHtml(text);
    loaded.current = key;
  }, [richVisible, state, target?.id, target?.name, markdown, text]);

  const save = useCallback(async () => {
    const request = live?.request;
    if (readOnly || saving || state !== "ready") return;
    if (!target) { setCreateError(undefined); setPicker("save"); return; }
    if (!request || !dirty) return;
    setSaving(true);
    setSaveError(false);
    try {
      if (target.host) {
        await writeHostFile(request, target.host.path, text, browserProfile().id, new AbortController().signal);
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
    if (!element) return;
    setText(htmlToMarkdown(element));
  }, []);

  const cannotSave = readOnly || (!!target && !dirty) || saving || state !== "ready";
  useRegisterTopbarActions([
    { id: "new", label: t("editor.new"), disabled: saving, onSelect: newDocument },
    { id: "open", label: t("editor.openFile"), disabled: saving, onSelect: () => setPicker("open") },
    { id: "save-as", label: t("editor.saveAs"), disabled: saving || state !== "ready", onSelect: saveAs },
    { id: "save", label: t("editor.save"), disabled: cannotSave, onSelect: () => void save() }
  ]);

  const updateFormat = useCallback(() => {
    if (!rich.current || !rich.current.contains(document.activeElement)) return;
    setFormat({
      bold: document.queryCommandState("bold"),
      italic: document.queryCommandState("italic"),
      strike: document.queryCommandState("strikeThrough")
    });
    const value = String(document.queryCommandValue("formatBlock") ?? "").toLowerCase();
    setBlock(value === "h1" || value === "h2" || value === "h3" || value === "blockquote" ? value : "p");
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

  const exec = (command: string, value?: string) => {
    rich.current?.focus();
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
    if (!range) return false;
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
    setLinkValue("https://");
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
    setLinkOpen(false);
  };

  const insertTask = () => {
    rich.current?.focus();
    document.execCommand("insertHTML", false, '<div data-task="true" class="md-task-line"><input type="checkbox"> Task</div>');
    syncRich();
  };

  const insertTable = () => {
    rich.current?.focus();
    document.execCommand("insertHTML", false,
      "<table><thead><tr><th>Column</th><th>Column</th><th>Column</th></tr></thead>" +
      "<tbody><tr><td></td><td></td><td></td></tr><tr><td></td><td></td><td></td></tr></tbody></table><p><br></p>");
    syncRich();
  };

  const insertCodeBlock = () => {
    rich.current?.focus();
    document.execCommand("insertHTML", false, "<pre><code>code</code></pre><p><br></p>");
    syncRich();
  };

  const openImage = () => {
    const selection = window.getSelection();
    savedRange.current = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
    setImageValue("https://");
    setImageOpen(true);
  };

  const applyImage = () => {
    if (!imageOpen) return;
    const url = imageValue.trim();
    const valid = /^(?:https?:\/\/|data:image\/)/i.test(url);
    rich.current?.focus();
    if (valid) {
      const selection = window.getSelection();
      if (savedRange.current && selection) {
        selection.removeAllRanges();
        selection.addRange(savedRange.current);
      }
      const image = document.createElement("img");
      image.src = url;
      image.alt = "";
      insertNode(image);
    }
    setImageOpen(false);
  };

  const rememberFormatSelection = () => {
    const selection = window.getSelection();
    formatRange.current = selection?.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
  };

  const applyInlineFormat = (command: string, value: string) => {
    if (readOnly) return;
    rich.current?.focus();
    const selection = window.getSelection();
    if (formatRange.current && selection) {
      selection.removeAllRanges();
      selection.addRange(formatRange.current);
    }
    document.execCommand("styleWithCSS", false, "true");
    document.execCommand(command, false, value);
    syncRich();
    updateFormat();
  };

  const applyFont = (token: MarkdownFont) => {
    setFontToken(token);
    applyInlineFormat("fontName", FONT_STACKS[token]);
  };

  const applyFontSize = (value: string) => {
    setFontSize(value);
    applyInlineFormat("fontSize", value);
  };

  const applyTextColor = (value: string) => {
    setTextColor(value);
    applyInlineFormat("foreColor", value);
  };

  const applyHighlight = (value: string) => {
    setHighlightColor(value);
    applyInlineFormat("hiliteColor", value);
  };

  /** The block around the caret, for markdown-style autoformatting. */
  const richBlock = () => {
    const selection = window.getSelection();
    const anchor = selection?.anchorNode;
    if (!anchor || !rich.current?.contains(anchor)) return null;
    const element = anchor.nodeType === Node.TEXT_NODE ? anchor.parentElement : anchor as HTMLElement;
    const block = element?.closest<HTMLElement>("p,div,h1,h2,h3,h4,h5,h6,li,blockquote,pre");
    if (!block || block === rich.current) return null;
    return { block, selection };
  };

  /** Turn a line that only contains `#`, `-`, `1.`, `>` or ``` into a block. */
  const applyBlockPrefix = (prefix: string) => {
    const current = richBlock();
    if (!current?.selection?.isCollapsed) return false;
    const block = current.block;
    if (block.tagName === "LI" || block.tagName === "PRE") return false;
    if ((block.textContent ?? "").trim() !== prefix) return false;
    block.textContent = "";
    const range = document.createRange();
    range.selectNodeContents(block);
    range.collapse(false);
    current.selection.removeAllRanges();
    current.selection.addRange(range);
    if (prefix === "-" || prefix === "*") document.execCommand("insertUnorderedList");
    else if (prefix === "1.") document.execCommand("insertOrderedList");
    else if (prefix === ">") document.execCommand("formatBlock", false, "blockquote");
    else if (/^#{1,3}$/.test(prefix)) document.execCommand("formatBlock", false, `h${prefix.length}`);
    else if (prefix === "```") document.execCommand("formatBlock", false, "pre");
    syncRich();
    updateFormat();
    return true;
  };

  const onRichClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const input = (event.target as HTMLElement).closest('input[type="checkbox"]') as HTMLInputElement | null;
    if (input) {
      event.preventDefault();
      if (readOnly) return;
      input.checked = !input.checked;
      syncRich();
    }
  };

  const onRichPaste = (event: ReactClipboardEvent<HTMLDivElement>) => {
    // Paste as plain text: never inject foreign HTML into the document.
    event.preventDefault();
    if (readOnly) return;
    const textValue = event.clipboardData.getData("text/plain");
    if (textValue) document.execCommand("insertText", false, textValue);
  };

  const onRichKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!readOnly && event.key === " " && !event.metaKey && !event.ctrlKey && !event.altKey &&
        !(window.getSelection()?.toString() ?? "")) {
      for (const prefix of ["```", "###", "##", "#", ">", "1.", "-", "*"]) {
        if (applyBlockPrefix(prefix)) {
          event.preventDefault();
          return;
        }
      }
    }
    if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      saveAs();
      return;
    }
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      event.stopPropagation();
      void save();
    }
    if (!readOnly && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
      event.preventDefault();
      event.stopPropagation();
      openLink();
    }
  };

  const onPlainKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((event.metaKey || event.ctrlKey) && event.shiftKey && event.key.toLowerCase() === "s") {
      event.preventDefault();
      saveAs();
      return;
    }
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void save();
    }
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
      <div className="editor__actions" role="group" aria-label={t("editor.documentActions")}>
        {!target ? <label className="editor__toggle">
          <input type="checkbox" role="switch" checked={draftMarkdown} onChange={(event) => setDraftMarkdown(event.target.checked)} />
          {t("editor.markdown")}
        </label> : null}
        {markdown && shellMode === "mobile" ? <select className="editor__modes" aria-label={t("editor.modeLabel")}
          value={mode} onChange={event => setMode(event.target.value as EditorMode)}>
          {(["edit", "split", "preview"] as const).map(value => <option key={value} value={value}>{t(`editor.mode.${value}`)}</option>)}
        </select> : markdown ? <RumahlButtonGroup className="editor__modes" label={t("editor.modeLabel")} value={mode} onChange={setMode}
          options={(["edit", "split", "preview"] as const).map(value => ({ value, label: t(`editor.mode.${value}`) }))} /> : null}
        {markdown ? null : <label className="editor__toggle">
          <input type="checkbox" role="switch" checked={wrap} onChange={(event) => setWrap(event.target.checked)} />
          {t("editor.wrap")}
        </label>}
        <Button className="editor__new" size="sm" variant="secondary" onClick={newDocument} disabled={saving}>{t("editor.new")}</Button>
        <Button className="editor__open" size="sm" variant="secondary" leftIcon={<FolderIcon />} aria-label={t("editor.openFile")}
          title={t("editor.openFile")} onClick={() => setPicker("open")} disabled={saving}><span className="editor__reload-label">{t("files.open")}</span></Button>
        <Button className="editor__save-as" size="sm" variant="secondary" onClick={saveAs} disabled={saving || state !== "ready"}>{t("editor.saveAs")}</Button>
        {target ? <Button className="editor__reload" size="sm" variant="secondary" leftIcon={<RefreshIcon />} aria-label={t("editor.reload")}
          onClick={() => { if (dirty) setReloadConfirm(true); else void load(); }} disabled={state === "loading" || saving}><span className="editor__reload-label">{t("editor.reload")}</span></Button> : null}
        <Button size="sm" variant="primary" onClick={() => void save()} loading={saving} disabled={cannotSave}>
          {t("editor.save")}
        </Button>
      </div>
    </header>;
  const tool = (icon: EditorTool, label: string, action: () => void, active?: boolean) => <Button
    className="editor__tool" variant="ghost" size="sm" aria-label={label} aria-pressed={active}
    disabled={readOnly} onMouseDown={event => event.preventDefault()} onClick={action}>
    <EditorToolIcon tool={icon} />
  </Button>;
  const moreItem = (icon: EditorTool, label: string, action: () => void) => <button
    type="button" role="menuitem" className="editor__more-item" onMouseDown={event => event.preventDefault()}
    onClick={() => { setMoreOpen(false); action(); }}>
    <EditorToolIcon tool={icon} /> <span>{label}</span>
  </button>;

  return <section className="editor" aria-label={t("editor.title")} onKeyDown={event => {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "o") {
      event.preventDefault();
      event.stopPropagation();
      if (!saving && !picker && !pending && !reloadConfirm) setPicker("open");
    }
  }}>
    {topbarHost ? createPortal(header, topbarHost) : header}

    {markdown && showWrite && state === "ready" ? <div className="editor__format" role="toolbar" aria-label={t("editor.format")}>
      <select
        className="editor__block"
        aria-label={t("editor.format.block")}
        value={block}
        disabled={readOnly}
        onChange={(event) => setBlockFormat(event.target.value as BlockFormat)}
      >
        <option value="p">{t("editor.format.paragraph")}</option>
        <option value="h1">{t("editor.format.h1")}</option>
        <option value="h2">{t("editor.format.h2")}</option>
        <option value="h3">{t("editor.format.h3")}</option>
        <option value="blockquote">{t("editor.format.quoteBlock")}</option>
      </select>
      <span className="editor__tool-sep" aria-hidden="true" />
      <div className="editor__format-group editor__format-group--type" role="group" aria-label={t("editor.format.typeGroup")}>
        <select className="editor__select editor__font" aria-label={t("editor.format.font")} value={fontToken}
          disabled={readOnly} onPointerDown={rememberFormatSelection}
          onChange={(event) => applyFont(event.target.value as MarkdownFont)}>
          <option value="sans">{t("editor.font.sans")}</option>
          <option value="serif">{t("editor.font.serif")}</option>
          <option value="mono">{t("editor.font.mono")}</option>
        </select>
        <select className="editor__select editor__size" aria-label={t("editor.format.size")} value={fontSize}
          disabled={readOnly} onPointerDown={rememberFormatSelection}
          onChange={(event) => applyFontSize(event.target.value)}>
          <option value="2">{t("editor.size.small")}</option>
          <option value="3">{t("editor.size.normal")}</option>
          <option value="4">{t("editor.size.large")}</option>
          <option value="5">{t("editor.size.huge")}</option>
        </select>
        <label className="editor__color">
          <span className="editor__color-swatch" style={{ background: textColor }} aria-hidden="true" />
          <input type="color" aria-label={t("editor.format.color")} value={textColor} disabled={readOnly}
            onPointerDown={rememberFormatSelection} onChange={(event) => applyTextColor(event.target.value)} />
        </label>
        <label className="editor__color">
          <span className="editor__color-swatch editor__color-swatch--highlight" style={{ background: highlightColor }} aria-hidden="true" />
          <input type="color" aria-label={t("editor.format.highlight")} value={highlightColor} disabled={readOnly}
            onPointerDown={rememberFormatSelection} onChange={(event) => applyHighlight(event.target.value)} />
        </label>
      </div>
      <span className="editor__tool-sep" aria-hidden="true" />
      <div className="editor__format-group" role="group" aria-label={t("editor.format.textGroup")}>
        {tool("bold", t("editor.format.bold"), () => exec("bold"), format.bold)}
        {tool("italic", t("editor.format.italic"), () => exec("italic"), format.italic)}
        {tool("link", t("editor.format.link"), openLink)}
      </div>
      <span className="editor__tool-sep" aria-hidden="true" />
      <div className="editor__format-group" role="group" aria-label={t("editor.format.blockGroup")}>
        {tool("list", t("editor.format.list"), () => exec("insertUnorderedList"))}
        {tool("numbered", t("editor.format.numbered"), () => exec("insertOrderedList"))}
      </div>
      <div className="editor__more" ref={moreRef}>
        <Button className="editor__tool editor__more-button" variant="ghost" size="sm"
          aria-label={t("editor.format.more")} aria-haspopup="menu"
          aria-expanded={moreOpen} disabled={readOnly} onMouseDown={event => event.preventDefault()}
          onClick={() => setMoreOpen(open => !open)}><span aria-hidden="true">⋯</span></Button>
        {moreOpen ? <div className="editor__more-menu" role="menu">
          {moreItem("strike", t("editor.format.strike"), () => exec("strikeThrough"))}
          {moreItem("code", t("editor.format.code"), insertInlineCode)}
          {moreItem("task", t("editor.format.task"), insertTask)}
          {moreItem("rule", t("editor.format.rule"), () => exec("insertHorizontalRule"))}
          {moreItem("table", t("editor.format.table"), insertTable)}
          {moreItem("image", t("editor.format.image"), openImage)}
          {moreItem("codeblock", t("editor.format.codeblock"), insertCodeBlock)}
          {moreItem("undo", t("editor.format.undo"), () => exec("undo"))}
          {moreItem("redo", t("editor.format.redo"), () => exec("redo"))}
        </div> : null}
      </div>
      {linkOpen ? <form className="editor__link" onSubmit={(event) => { event.preventDefault(); applyLink(); }}>
        <input
          autoFocus
          type="url"
          value={linkValue}
          aria-label={t("editor.linkUrl")}
          onChange={(event) => setLinkValue(event.target.value)}
          onKeyDown={(event) => { if (event.key === "Escape") setLinkOpen(false); }}
        />
        <Button size="sm" variant="primary" type="submit">{t("editor.linkApply")}</Button>
        <Button size="sm" variant="ghost" type="button" onClick={() => setLinkOpen(false)}>{t("editor.linkCancel")}</Button>
      </form> : null}
      {imageOpen ? <form className="editor__link" onSubmit={(event) => { event.preventDefault(); applyImage(); }}>
        <input
          autoFocus
          type="url"
          value={imageValue}
          aria-label={t("editor.imageUrl")}
          onChange={(event) => setImageValue(event.target.value)}
          onKeyDown={(event) => { if (event.key === "Escape") setImageOpen(false); }}
        />
        <Button size="sm" variant="primary" type="submit">{t("editor.imageApply")}</Button>
        <Button size="sm" variant="ghost" type="button" onClick={() => setImageOpen(false)}>{t("editor.imageCancel")}</Button>
      </form> : null}
    </div> : null}

    {state === "ready" ? <div className={`editor__panes${showPreview && showWrite ? " is-split" : ""}`}>
      {showWrite ? <div className="editor__pane editor__pane--write">
        {markdown ? <div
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
          onPaste={onRichPaste}
          onKeyDown={onRichKeyDown}
          onBlur={syncRich}
        /> : <textarea
          ref={area}
          data-code={!!target && !/\.(txt|text|rst|adoc)$/i.test(name)}
          autoFocus
          placeholder={t("editor.placeholder")}
          className={`editor__area${wrap ? " is-wrapped" : ""}`}
          value={text}
          onChange={(event) => { setText(event.target.value); updateCursor(); }}
          onKeyDown={onPlainKeyDown}
          onSelect={updateCursor}
          onClick={updateCursor}
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          autoComplete="off"
          readOnly={readOnly}
          aria-label={t("editor.textArea", { name })}
        />}
      </div> : null}
      {showPreview ? <div className="editor__pane editor__pane--preview">
        <article className="editor__sheet">
          <MarkdownDocument source={text} />
        </article>
      </div> : null}
    </div> : <div className="editor__state" role="status">
      <h2>{state === "loading" ? t("editor.loading") : t("editor.errorTitle")}</h2>
      <p>{state === "loading" ? t("editor.loadingHelp") : state === "missing" ? t("editor.error.missing") : state === "binary" ? t("editor.error.binary") : state === "limit" ? t("editor.error.limit") : t("editor.error.unavailable")}</p>
      {state !== "loading" ? <Button size="sm" onClick={() => void load()}>{t("editor.reload")}</Button> : null}
    </div>}

    <footer className="editor__status">
      {markdown ? <>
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
      error={openError} onClose={() => { setOpenError(undefined); setPicker(null); }} onOpen={item => {
        const file = { id: item.key, name: item.name };
        const result = resolveFile(file);
        if ("error" in result) { setOpenError(fileOpenMessage(result.error, t)); return; }
        setOpenError(undefined);
        setPicker(null);
        if (result.program !== "text") { open(result.path); return; }
        const request = { file, navigateTo: result.path };
        if (dirty) setPending(request);
        else openDocument(request);
      }} /> : null}
    <RumahlDialog open={!!pending} onClose={cancelOpen} title={t("editor.discard")}
      description={t("editor.discardHelp")} application={t("editor.title")} destructive
      confirmLabel={t("files.open")} cancelLabel={t("editor.keepEditing")}
      onConfirm={() => { if (pending) openDocument(pending); }} />
    <RumahlDialog open={reloadConfirm} onClose={() => setReloadConfirm(false)}
      title={t("editor.reloadConfirm")} description={t("editor.reloadConfirmHelp")} application={t("editor.title")}
      confirmLabel={t("editor.reload")} cancelLabel={t("editor.keepEditing")} destructive
      onConfirm={() => { setReloadConfirm(false); void load(); }} />
    <RumahlDialog open={newConfirm} onClose={() => setNewConfirm(false)}
      title={t("editor.discard")} description={t("editor.discardHelp")} application={t("editor.title")} destructive
      confirmLabel={t("editor.new")} cancelLabel={t("editor.keepEditing")}
      onConfirm={resetDocument} />
  </section>;
}
