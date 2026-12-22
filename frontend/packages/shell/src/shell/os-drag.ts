/** File and app identities used by rumahl surfaces. Never carry host paths. */
const OS_FILE = "application/x-rumahl-file";
const OS_APP = "application/x-rumahl-app";
export type OsDragItem =
  | { kind: "file"; id: string; name: string; directory: boolean }
  | { kind: "app"; id: string };

let activeOsDrag: OsDragItem | null = null;
if (typeof window !== "undefined") {
  window.addEventListener("dragend", () => { activeOsDrag = null; }, true);
}

export function writeOsDrag(transfer: DataTransfer, item: OsDragItem) {
  activeOsDrag = item;
  transfer.effectAllowed = item.kind === "file" ? "copyMove" : "copy";
  transfer.setData(item.kind === "file" ? OS_FILE : OS_APP, JSON.stringify(item));
}

/** The item being dragged in this document; used for dragover feedback. */
export function currentOsDrag(): OsDragItem | null {
  return activeOsDrag;
}

export function clearOsDrag() {
  activeOsDrag = null;
}

export function hasOsDrag(transfer: DataTransfer) {
  return hasOsFileDrag(transfer) || hasOsAppDrag(transfer);
}

export function hasOsFileDrag(transfer: DataTransfer) {
  return Array.from(transfer.types).includes(OS_FILE);
}

export function hasOsAppDrag(transfer: DataTransfer) {
  return Array.from(transfer.types).includes(OS_APP);
}

export function readOsDrag(transfer: DataTransfer): OsDragItem | null {
  try {
    const raw = transfer.getData(OS_FILE) || transfer.getData(OS_APP);
    if (!raw || raw.length > 2048) return null;
    const value = JSON.parse(raw) as Partial<OsDragItem>;
    if (typeof value.id !== "string") return null;
    if (value.kind === "app" && /^[A-Za-z0-9._-]{1,255}$/.test(value.id)) return { kind: "app", id: value.id };
    if (value.kind === "file" && /^[A-Za-z0-9._-]{1,128}$/.test(value.id) && value.id !== "root" &&
      typeof value.name === "string" && value.name.length > 0 && value.name.length <= 255 &&
      typeof value.directory === "boolean") {
      return { kind: "file", id: value.id, name: value.name, directory: value.directory };
    }
  } catch { /* Ignore payloads from other applications. */ }
  return null;
}
