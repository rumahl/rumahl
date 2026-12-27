import { useEffect, useState } from "react";
import { ExplorerDialog } from "../apps/files/ExplorerDialog";
import { useI18n } from "../i18n";
import type { ShellRequest } from "../snapshot-client";
import { streamFramePath } from "../stream-client";

type PickerInfo = { mode: "file" | "folder" | "save"; multiple: boolean; name: string; manual: boolean };
type Reply = { selection: "cancel" } | { selection: "open"; ids: string[] } | { selection: "save"; parent: string; name: string };

export function StreamFilePicker({ request, streamId, pickerId, application, onClose }: {
  request: ShellRequest;
  streamId: string;
  pickerId: string;
  application: string;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const [info, setInfo] = useState<PickerInfo>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const path = `${streamFramePath(streamId)}file-picker`;

  useEffect(() => {
    const controller = new AbortController();
    async function refresh() {
      try {
        const response = await request(`${path}?request=${encodeURIComponent(pickerId)}`, { cache: "no-store", signal: controller.signal });
        if (controller.signal.aborted) return;
        if (response.status === 404) { onClose(); return; }
        if (!response.ok) return;
        const value: unknown = await response.json();
        if (!controller.signal.aborted && value && typeof value === "object" && "mode" in value &&
          (value.mode === "file" || value.mode === "folder" || value.mode === "save") &&
          "multiple" in value && typeof value.multiple === "boolean" &&
          "name" in value && typeof value.name === "string") {
          setInfo({ mode: value.mode, multiple: value.multiple, name: value.name, manual: "manual" in value && value.manual === true });
        }
      } catch {
        // A temporary disconnect will retry; a cancelled guest request returns 404.
      }
    }
    void refresh();
    const timer = window.setInterval(() => { void refresh(); }, 2500);
    return () => { controller.abort(); window.clearInterval(timer); };
  }, [path, pickerId, request, onClose]);

  async function send(reply: Reply) {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const result = await request(path, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        credentials: "same-origin",
        body: JSON.stringify({ request: pickerId, ...reply })
      });
      if (result.ok || result.status === 404 || reply.selection === "cancel") { onClose(); return; }
      setError(t(result.status === 413 ? "files.limit" : result.status === 409 ? "stream.filesNameConflict" : "stream.filesUnavailable", { title: application }));
    } catch {
      if (reply.selection === "cancel") onClose();
      else setError(t("stream.filesUnavailable", { title: application }));
    } finally {
      setBusy(false);
    }
  }

  if (!info) return null;
  const descriptionKey = info.manual ? (info.mode === "folder" ? "stream.filesShareFolderDescription" : "stream.filesShareDescription")
    : info.mode === "folder" ? "stream.filesFolderDescription"
    : info.multiple ? "stream.filesFilesDescription" : "stream.filesFileDescription";
  const props = {
    application, busy, error, description: t(descriptionKey, { title: application }),
    title: t(info.manual ? info.mode === "folder" ? "stream.shareFolder" : "stream.shareFiles" :
      info.mode === "save" ? "stream.filesSave" : info.mode === "folder" ? "stream.filesFolder" :
      info.multiple ? "stream.filesOpenMany" : "stream.filesOpen"),
    onClose: () => void send({ selection: "cancel" })
  };
  if (info.mode === "save") return <ExplorerDialog {...props} mode="save" defaultName={info.name}
    onSave={(parent, name) => void send({ selection: "save", parent, name })} />;
  if (info.mode === "folder") return <ExplorerDialog {...props} mode="folder" exclude="root"
    onChoose={folder => void send({ selection: "open", ids: [folder.id] })} />;
  if (info.multiple) return <ExplorerDialog {...props} mode="grant" disabled={false}
    onGrant={files => void send({ selection: "open", ids: files.map(file => file.key) })}>{null}</ExplorerDialog>;
  return <ExplorerDialog {...props} mode="open" onOpen={file => void send({ selection: "open", ids: [file.key] })} />;
}
