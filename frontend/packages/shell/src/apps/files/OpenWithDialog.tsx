import { Button, RumahlModal } from "@rumahl/ui/components";
import { CheckIcon } from "../../icons";
import { useI18n } from "../../i18n";
import { fileAssociation, fileHandlers, type FileHandler } from "./fileTypes";
import { OpenIcon } from "./icons";

function ProgramOption({ handler, current, onChoose, focus }: {
  handler: FileHandler;
  current: boolean;
  onChoose: (handler: FileHandler) => void;
  focus: boolean;
}) {
  const { t } = useI18n();
  const available = handler.installed && Boolean(handler.appPath);
  const label = handler.id === "text" ? t("files.program.text")
    : handler.id === "image" ? t("files.program.image")
      : handler.id === "media" ? t("files.program.media")
        : handler.id === "pdf" ? t("files.program.pdf")
          : handler.label;
  return <button
    type="button"
    className={`files-openwith__option${current ? " is-current" : ""}`}
    disabled={!available}
    data-autofocus={focus ? "" : undefined}
    onClick={() => onChoose(handler)}
  >
    <span className="files-openwith__icon" aria-hidden="true">{current ? <CheckIcon /> : <OpenIcon />}</span>
    <span className="files-openwith__copy">
      <strong>{label}</strong>
      {!available ? <small>{t("files.programUnavailable")}</small> : current ? <small>{t("files.programDefault")}</small> : null}
    </span>
  </button>;
}

/** Chooses which program opens one file and remembers that program for the type. */
export function OpenWithDialog({ fileName, onClose, onChoose }: {
  fileName: string;
  onClose: () => void;
  onChoose: (handler: FileHandler) => void;
}) {
  const { t } = useI18n();
  const current = fileAssociation(fileName);
  const firstAvailable = fileHandlers.find((handler) => handler.installed && handler.appPath);
  const focusId = (current && current.installed && current.appPath ? current : firstAvailable)?.id;

  return <RumahlModal
    open
    onClose={onClose}
    title={t("files.openWith")}
    description={t("files.openWithDescription", { name: fileName })}
    application={t("files.title")}
    closeLabel={t("files.cancel")}
    className="files-openwith-dialog"
    actions={<Button variant="ghost" onClick={onClose}>{t("files.cancel")}</Button>}
  >
    <div className="files-openwith">
      {fileHandlers.map((handler) => <ProgramOption
        key={handler.id}
        handler={handler}
        current={current?.id === handler.id}
        focus={handler.id === focusId}
        onChoose={onChoose}
      />)}
    </div>
  </RumahlModal>;
}
