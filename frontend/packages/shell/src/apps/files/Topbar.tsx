import { useI18n } from "../../i18n";
import { PathBar, type PathCrumb, type PathOption } from "./PathBar";
import {
  ArrowLeftIcon,
  ArrowRightIcon,
  ArrowUpIcon,
  FilePlusIcon,
  FolderIcon,
  MoveIcon,
  PlusIcon,
  UploadIcon,
} from "./icons";
import type { Nav } from "./types";
import { TopbarSearch } from "./TopbarSearch";
import { ViewSwitch } from "./ViewSwitch";

export interface TopbarProps {
  nav: Nav;
  /** Canonical rumahl path of the current folder. */
  addressPath: string;
  /** Friendly display path shown in the address bar when not editing. */
  displayPath?: string | undefined;
  /** Crumbs from the area root to the current folder. */
  crumbs: readonly PathCrumb[];
  /** Advanced mode shows the Windows-style crumbs; guided keeps the input. */
  advanced: boolean;
  compact: boolean;
  writable: boolean;
  canBack: boolean;
  canForward: boolean;
  canUp: boolean;
  busy: boolean;
  canPaste: boolean;
  view: "grid" | "list";
  search: string;
  onNavigate: (next: Nav) => void;
  onAddress: (input: string) => void;
  onNavigateCrumb: (index: number) => void;
  onCrumbOptions: (index: number) => Promise<readonly PathOption[]>;
  onBack: () => void;
  onForward: () => void;
  onUp: () => void;
  onView: (view: "grid" | "list") => void;
  onSearch: (value: string) => void;
  onNewFolder: () => void;
  onNewFile: () => void;
  onUpload: () => void;
  onPaste: () => void;
}

export function Topbar(props: TopbarProps) {
  const { t } = useI18n();
  return <div className={`files-topbar${props.compact ? " files-topbar--compact" : ""}`}>
    <div className="files-topbar__command">
      <div className="files-topbar__group files-topbar__group--nav" role="group" aria-label={t("files.path")}>
        <button className="files-icon-btn" type="button" disabled={!props.canBack} onClick={props.onBack} aria-label={t("files.back")} title={t("files.back")}><ArrowLeftIcon /></button>
        <button className="files-icon-btn" type="button" disabled={!props.canForward} onClick={props.onForward} aria-label={t("files.forward")} title={t("files.forward")}><ArrowRightIcon /></button>
        <button className="files-icon-btn" type="button" disabled={!props.canUp} onClick={props.onUp} aria-label={t("files.up")} title={t("files.up")}><ArrowUpIcon /></button>
      </div>
      <div className="files-topbar__path" onClick={(event) => {
        const target = event.target as Element;
        if (target.closest("button, input, form, .files-path")) return;
        const host = event.currentTarget;
        const edit = host.querySelector<HTMLButtonElement>(".files-path__edit");
        if (edit) edit.click();
        else host.querySelector<HTMLInputElement>(".files-address__input")?.focus();
      }}>
        <FolderIcon className="files-topbar__path-icon" />
        <PathBar
          path={props.addressPath}
          displayPath={props.displayPath}
          crumbs={props.crumbs}
          advanced={props.advanced}
          busy={props.busy}
          onNavigate={props.onNavigateCrumb}
          onOptions={props.onCrumbOptions}
          onSubmit={props.onAddress}
        />
      </div>
      {!props.compact ? (props.writable
        ? <div className="files-topbar__group files-topbar__group--actions">
            <button className="files-icon-btn files-topbar__action" type="button" disabled={props.busy} onClick={props.onNewFolder} aria-label={t("files.newFolder")} title={t("files.newFolder")}><PlusIcon /><span className="files-action-label">{t("files.newFolder")}</span></button>
            <button className="files-icon-btn files-topbar__action" type="button" disabled={props.busy} onClick={props.onNewFile} aria-label={t("files.newFile")} title={t("files.newFile")}><FilePlusIcon /><span className="files-action-label">{t("files.newFile")}</span></button>
            <button type="button" className="files-icon-btn files-topbar__action files-upload" title={t("files.upload")}
              aria-label={t("files.uploadAction")} disabled={props.busy} onClick={props.onUpload}>
              <UploadIcon /><span className="files-action-label">{t("files.uploadAction")}</span>
            </button>
            {props.canPaste ? <button className="files-icon-btn files-topbar__action" type="button" disabled={props.busy} onClick={props.onPaste} aria-label={t("files.moveHere")} title={t("files.moveHere")}><MoveIcon /><span className="files-action-label">{t("files.moveHere")}</span></button> : null}
          </div>
        : <span className="files-readonly files-topbar__readonly">{t("files.readOnly")}</span>) : null}
      {!props.compact ? <TopbarSearch value={props.search} onChange={props.onSearch} /> : null}
      {!props.compact ? <ViewSwitch view={props.view} onView={props.onView} /> : null}
    </div>
  </div>;
}
