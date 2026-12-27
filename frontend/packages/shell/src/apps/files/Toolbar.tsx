import { useI18n } from "../../i18n";
import { ArrowLeftIcon, ArrowRightIcon, ArrowUpIcon, FilePlusIcon, MoveIcon, PlusIcon, UploadIcon } from "./icons";
import { TopbarSearch } from "./TopbarSearch";
import { ViewSwitch } from "./ViewSwitch";

export interface ToolbarProps {
  writable: boolean;
  canBack: boolean;
  canForward: boolean;
  canUp: boolean;
  busy: boolean;
  canPaste: boolean;
  view: "grid" | "list";
  search: string;
  onBack: () => void;
  onForward: () => void;
  onUp: () => void;
  onView: (view: "grid" | "list") => void;
  onSearch: (value: string) => void;
  onNewFolder: () => void;
  onNewFile: () => void;
  onUpload: () => void;
  onPaste: () => void;
  /** Hide navigation buttons when the titlebar already carries them. */
  showNav?: boolean;
}

export function Toolbar(props: ToolbarProps) {
  const { t } = useI18n();
  return <div className="files-toolbar" role="toolbar" aria-label={t("files.actions")}>
    {props.showNav === false ? null : <div className="files-toolbar__group files-toolbar__group--nav">
      <button className="btn files-icon-btn" type="button" disabled={!props.canBack} onClick={props.onBack} aria-label={t("files.back")} title={t("files.back")}><ArrowLeftIcon /></button>
      <button className="btn files-icon-btn" type="button" disabled={!props.canForward} onClick={props.onForward} aria-label={t("files.forward")} title={t("files.forward")}><ArrowRightIcon /></button>
      <button className="btn files-icon-btn" type="button" disabled={!props.canUp} onClick={props.onUp} aria-label={t("files.up")} title={t("files.up")}><ArrowUpIcon /></button>
    </div>}
    {props.writable
      ? <div className="files-toolbar__group files-toolbar__group--actions">
          <button className="btn files-icon-btn files-action-btn" type="button" disabled={props.busy} onClick={props.onNewFolder} aria-label={t("files.newFolder")} title={t("files.newFolder")}><PlusIcon /><span className="files-action-label">{t("files.newFolder")}</span></button>
          <button className="btn files-icon-btn files-action-btn" type="button" disabled={props.busy} onClick={props.onNewFile} aria-label={t("files.newFile")} title={t("files.newFile")}><FilePlusIcon /><span className="files-action-label">{t("files.newFile")}</span></button>
          <button type="button" className="btn files-icon-btn files-action-btn files-upload" title={t("files.upload")}
            aria-label={t("files.uploadAction")} disabled={props.busy} onClick={props.onUpload}>
            <UploadIcon /><span className="files-action-label">{t("files.uploadAction")}</span>
          </button>
          {props.canPaste ? <button className="btn files-icon-btn files-action-btn" type="button" disabled={props.busy} onClick={props.onPaste} aria-label={t("files.moveHere")} title={t("files.moveHere")}><MoveIcon /><span className="files-action-label">{t("files.moveHere")}</span></button> : null}
        </div>
      : <span className="files-readonly">{t("files.readOnly")}</span>}
    <span className="files-toolbar__spacer" />
    <TopbarSearch value={props.search} onChange={props.onSearch} />
    <ViewSwitch view={props.view} onView={props.onView} />
  </div>;
}
