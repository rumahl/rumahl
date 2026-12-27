import { useEffect, useRef, useState, type DragEvent } from "react";
import { useI18n } from "../../i18n";
import { hasOsFileDrag, readOsDrag, type OsDragItem } from "../../shell/os-drag";
import { UploadIcon } from "./icons";

type InternalFile = Extract<OsDragItem, { kind: "file" }>;
export interface InternalFileDrop {
  enabled: boolean;
  onDrop: (item: InternalFile) => void;
}

/** Leave internal moves (which carry a file key, not browser Files) to FileViews. */
export function useFileDrop(
  enabled: boolean,
  receive: (files: File[]) => void,
  picture = false,
  internal?: InternalFileDrop,
) {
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
  function internalDrag(event: DragEvent) {
    return !!internal?.enabled && !!event.dataTransfer && hasOsFileDrag(event.dataTransfer);
  }
  return {
    handlers: {
      onDragEnter(event: DragEvent) {
        if (external(event)) {
          depth.current++;
          setActive(true);
          return;
        }
        if (internalDrag(event)) event.preventDefault();
      },
      onDragOver(event: DragEvent) {
        if (external(event)) {
          event.dataTransfer.dropEffect = enabled ? "copy" : "none";
          return;
        }
        if (internalDrag(event)) {
          event.preventDefault();
          event.dataTransfer.dropEffect = "move";
        }
      },
      onDragLeave(event: DragEvent) {
        if (external(event) && --depth.current <= 0) reset();
      },
      onDrop(event: DragEvent) {
        if (external(event)) {
          reset();
          const files = Array.from(event.dataTransfer.files);
          if (enabled && files.length) receive(files);
          return;
        }
        if (internalDrag(event)) {
          event.preventDefault();
          event.stopPropagation();
          const item = readOsDrag(event.dataTransfer);
          if (item?.kind === "file") internal!.onDrop(item);
        }
      }
    },
    overlay: active && enabled ? <div className="files-drop" role="status">
      <UploadIcon />
      <strong>{t(picture ? "profile.dropPicture" : "files.dropHere")}</strong>
      {picture && <small>{t("profile.imageHelp")}</small>}
    </div> : null
  };
}
