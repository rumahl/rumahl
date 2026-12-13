import { useEffect, useRef, useState, type DragEvent } from "react";
import { useI18n } from "../../i18n";
import { UploadIcon } from "./icons";

/** Leave internal moves (which carry a file key, not browser Files) to FileViews. */
export function useFileDrop(enabled: boolean, receive: (files: File[]) => void, picture = false) {
  const { t } = useI18n();
  const [active, setActive] = useState(false);
  const depth = useRef(0);
  function reset() {
    depth.current = 0;
    setActive(false);
  }
  useEffect(() => {
    if (!active) return;
    window.addEventListener("dragend", reset);
    window.addEventListener("drop", reset);
    window.addEventListener("blur", reset);
    return () => {
      window.removeEventListener("dragend", reset);
      window.removeEventListener("drop", reset);
      window.removeEventListener("blur", reset);
    };
  }, [active]);
  function external(event: DragEvent) {
    if (!Array.from(event.dataTransfer.types).includes("Files")) return false;
    event.preventDefault();
    event.stopPropagation();
    return true;
  }
  return {
    handlers: {
      onDragEnter(event: DragEvent) {
        if (!external(event)) return;
        depth.current++;
        setActive(true);
      },
      onDragOver(event: DragEvent) {
        if (!external(event)) return;
        event.dataTransfer.dropEffect = enabled ? "copy" : "none";
      },
      onDragLeave(event: DragEvent) {
        if (external(event) && --depth.current <= 0) reset();
      },
      onDrop(event: DragEvent) {
        if (!external(event)) return;
        reset();
        const files = Array.from(event.dataTransfer.files);
        if (enabled && files.length) receive(files);
      }
    },
    overlay: active && enabled ? <div className="files-drop" role="status">
      <UploadIcon />
      <strong>{t(picture ? "profile.dropPicture" : "files.dropHere")}</strong>
      {picture && <small>{t("profile.imageHelp")}</small>}
    </div> : null
  };
}
