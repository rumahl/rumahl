import { useEffect, useRef, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { RumahlModal } from "../../components/RumahlDialog";
import { useI18n } from "../../i18n";
import { useShell } from "../../shell/ShellContext";
import { FileGrid, FileList, type ViewProps } from "./FileViews";
import { ArrowLeftIcon, ArrowRightIcon, ArrowUpIcon, ChevronRightIcon, FolderIcon, UploadIcon } from "./icons";
import { useFileDrop } from "./useFileDrop";
import { SearchField } from "./SearchField";
import { freshStore, ROOT, type Item, type StoreCrumb } from "./types";
import { useExplorer } from "./useExplorer";
import { ViewSwitch } from "./ViewSwitch";
import "./files.css";
import "./explorer-dialog.css";

type PickerProps = {
  title: string;
  application: string;
  onClose: () => void;
  busy?: boolean;
  error?: string | undefined;
} & (
  | { mode: "open"; onOpen: (item: Item) => void; pictureUpload?: (file: File, upload: () => Promise<boolean>) => void }
  | { mode: "save"; defaultName: string; onSave: (parent: string, name: string) => void }
  | { mode: "folder"; exclude?: string; onChoose: (folder: StoreCrumb) => void }
  | { mode: "grant"; description: string; children: ReactNode; disabled: boolean; onGrant: (files: Item[]) => void }
);

const PAGE_SIZE = 200;
const MAX_PICKS = 16;
const pictureName = /\.(png|jpe?g|webp)$/i;

/** Personal files only. Navigation and file views are shared with Files, but
 * the caller owns the final action. Opening an entry never grants app access. */
export function ExplorerDialog(props: PickerProps) {
  const { t } = useI18n();
  const { live } = useShell();
  const [view, setView] = useState<"grid" | "list">("list");
  const [page, setPage] = useState(0);
  const [search, setSearch] = useState("");
  const [name, setName] = useState(props.mode === "save" ? props.defaultName : "");
  const [selection, setSelection] = useState<ReadonlySet<string>>(new Set());
  const [shortcuts, setShortcuts] = useState<Item[]>([]);
  const path = useRef<HTMLElement>(null);
  const surface = useRef<HTMLDivElement>(null);
  const focusAfterNavigation = useRef(false);
  const explorer = useExplorer(live?.request ?? null, "", false, { page, pageSize: PAGE_SIZE, strictPage: true, search });
  const { nav, entries, loading, error, storeParent } = explorer;
  const foldersOnly = props.mode === "folder";
  const pictureUpload = props.mode === "open" ? props.pictureUpload : undefined;
  const uploadInput = useRef<HTMLInputElement>(null);
  const [invalidUpload, setInvalidUpload] = useState(false);
  const uploadEnabled = props.mode === "open" && !!live && !props.busy && !loading && !explorer.busy;
  function upload(files: File[]) {
    const file = files[0];
    if (!file || !uploadEnabled) return;
    explorer.clearError();
    setInvalidUpload(false);
    if (pictureUpload) {
      if (files.length !== 1 || !pictureName.test(file.name)) { setInvalidUpload(true); return; }
      pictureUpload(file, () => explorer.upload(file));
    } else {
      void explorer.uploadMany(files);
    }
  }
  const drop = useFileDrop(uploadEnabled, upload, !!pictureUpload);
  const multiple = props.mode === "grant";
  const exclude = props.mode === "folder" ? props.exclude : undefined;
  const items = foldersOnly ? entries.filter(item => item.directory && item.key !== exclude)
    : pictureUpload ? entries.filter(item => item.directory || pictureName.test(item.name)) : entries;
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
    : props.mode === "save" ? !enterFolder && invalidName : props.mode === "open" && !first);

  useEffect(() => {
    if (storeParent === ROOT.id && !search && !page && !loading && !error) {
      setShortcuts(entries.filter(entry => entry.directory && entry.key !== exclude).slice(0, 10));
    }
  }, [storeParent, search, page, loading, error, entries, exclude]);
  useEffect(() => {
    if (path.current) path.current.scrollLeft = path.current.scrollWidth;
  }, [nav]);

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
    else if (first?.directory) open(first);
    else if (props.mode === "save") props.onSave(storeParent, name.trim());
    else if (props.mode === "grant") props.onGrant(picked);
    else if (first) props.onOpen(first);
  }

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
  const busy = props.busy || explorer.busy;
  const cancel = () => { if (!busy) props.onClose(); };
  return <RumahlModal open application={props.application} title={props.title} className="explorer-dialog"
    {...(multiple ? { description: props.description } : {})} onClose={cancel} closeLabel={t("files.dismiss")}
    actions={<>
      {props.mode === "open" && <>
        <input ref={uploadInput} hidden type="file" multiple={!pictureUpload} accept={pictureUpload ? "image/png,image/jpeg,image/webp" : undefined}
          onChange={event => { upload(Array.from(event.target.files ?? [])); event.target.value = ""; }} />
        <Button className="picker-upload" disabled={!uploadEnabled} type="button" onClick={() => uploadInput.current?.click()}>
          <UploadIcon />{t("files.uploadAction")}
        </Button>
      </>}
      <Button variant="ghost" type="button" disabled={busy} onClick={cancel}>{t(multiple ? "filesBridge.decline" : "files.cancel")}</Button>
      <Button variant="primary" type="button" disabled={disabled} onClick={confirm}>
        {t(multiple ? "filesBridge.grant" : foldersOnly ? "files.chooseFolder" : props.mode === "save" && !enterFolder ? "files.save" : "files.open")}
      </Button>
    </>}>
    <div inert={busy} onKeyDown={event => event.stopPropagation()}>
      <div className="files-app picker-browser" data-view={view} {...drop.handlers}>
        {drop.overlay}
        <aside className="files-app__sidebar">
          <nav aria-label={t("files.locations")}>
            <h3 className="files-app__heading">{t("files.personalGroup")}</h3>
            {[{ key: ROOT.id, name: t("files.root") }, ...shortcuts].map(item =>
              <button type="button" key={item.key} className={`files-nav${storeParent === item.key ? " is-active" : ""}`}
                aria-current={storeParent === item.key ? "page" : undefined}
                onClick={() => navigate(() => explorer.navigate(item.key === ROOT.id ? freshStore()
                  : { ...freshStore(), trail: [ROOT, { id: item.key, name: item.name }] }))}>
                <FolderIcon className="files-nav__icon" /><span className="files-nav__label">{item.name}</span>
              </button>)}
          </nav>
        </aside>
        <div className="files-app__main">
          <div className="files-toolbar">
            <div className="files-toolbar__group">
              <button type="button" className="btn files-icon-btn" aria-label={t("files.back")} disabled={!explorer.canBack} onClick={() => navigate(explorer.back)}><ArrowLeftIcon /></button>
              <button type="button" className="btn files-icon-btn" aria-label={t("files.forward")} disabled={!explorer.canForward} onClick={() => navigate(explorer.forward)}><ArrowRightIcon /></button>
              <button type="button" className="btn files-icon-btn" aria-label={t("files.up")} disabled={!explorer.canUp} onClick={() => navigate(explorer.up)}><ArrowUpIcon /></button>
            </div>
            <SearchField className="files-search" value={search} onChange={value => { setSelection(new Set()); setPage(0); setSearch(value); }} />
            <ViewSwitch view={view} onView={setView} />
          </div>
          <nav ref={path} className="picker-path" aria-label={t("files.locations")}>
            {nav.trail.map((crumb, index) => <button key={crumb.id} type="button" disabled={crumb.id === storeParent}
              aria-label={index === 0 && nav.trail.length > 1 ? t("filesBridge.backToFiles") : undefined}
              onClick={() => navigate(() => explorer.navigate({ ...nav, trail: nav.trail.slice(0, index + 1) }))}>
              {index > 0 ? <ChevronRightIcon /> : <FolderIcon />}{crumb.name || t("files.root")}
            </button>)}
          </nav>
          <div ref={surface} tabIndex={-1} key={JSON.stringify([storeParent, page, search])} className="files-surface" aria-busy={loading}
            onClick={event => { if (event.target === event.currentTarget) setSelection(new Set()); }}>
            {!live || (error && !entries.length) ? <p className="picker-message" role="alert">{t(error ? `files.${error}` : "filesBridge.unavailable")} <Button size="sm" onClick={explorer.refresh}>{t("files.refresh")}</Button></p>
              : loading || !items.length ? <p className="picker-message" role="status">{t(loading ? "files.loading" : search ? "files.noMatches" : foldersOnly ? "files.noFolders" : pictureUpload ? "profile.noPictures" : "files.empty")}</p>
              : view === "grid" ? <FileGrid {...viewProps} /> : <FileList {...viewProps} />}
          </div>
          {pages > 1 ? <nav className="files-pager" aria-label={t("files.pages")}>
            <button type="button" className="files-pager__button" disabled={!page} onClick={() => { setSelection(new Set()); setPage(page - 1); }}>{t("files.previousPage")}</button>
            <span>{t("files.pageOf", { page: page + 1, pages })}</span>
            <button type="button" className="files-pager__button" disabled={page + 1 >= pages} onClick={() => { setSelection(new Set()); setPage(page + 1); }}>{t("files.nextPage")}</button>
          </nav> : null}
        </div>
      </div>
      {props.mode === "save" ? <label className="picker-name">{t("files.name")}
        <input className="rumahl-input" data-autofocus value={name} maxLength={255}
          onFocus={event => event.target.setSelectionRange(0, name.lastIndexOf(".") > 0 ? name.lastIndexOf(".") : name.length)}
          onChange={event => { setName(event.target.value); setSelection(new Set()); }}
          onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); confirm(); } }} />
      </label> : <div className="picker-summary" role="status">
        {foldersOnly ? <><FolderIcon />{folder.name || t("files.root")}</> : picked.length > 1 ? t("files.selectedCount", { count: picked.length }) : first?.name || t(pictureUpload ? "profile.pictureHelp" : "files.chooseFile")}
      </div>}
      {multiple ? props.children : null}
      {error && entries.length ? <p role="alert">{t(`files.${error}`)}</p>
        : invalidUpload || props.error ? <p role="alert">{invalidUpload ? t("profile.imageError") : props.error}</p> : null}
    </div>
  </RumahlModal>;
}
