import { useCallback } from "react";
import type { useI18n } from "../../i18n";
import { useDisabledApps } from "../../preferences/disabled-apps";
import { extensionOf, fileAssociation, type FileHandler } from "./fileTypes";
import type { HostArea } from "./types";

type FileTarget = { name: string } & ({ id: string } | { area: HostArea; path: string });
export interface OpenError { name: string; extension: string; program?: string }
type Resolution = { path: string; program: string } | { error: OpenError };

/** Only the shell's registered handlers supply routes. File names and IDs are
 * data and never become a URL, a download, or a grant to an installed app. */
export function resolveFileOpen(file: FileTarget, disabled: readonly string[] = [], selected?: FileHandler): Resolution {
  const { name } = file;
  const handler = selected ?? fileAssociation(name);
  if (!handler) return { error: { name, extension: extensionOf(name) } };
  if (!handler.installed || !handler.appPath || disabled.some(id => handler.appPath === "/app/" + id)) {
    return { error: { name, extension: extensionOf(name), program: handler.label } };
  }
  const params = "id" in file
    ? new URLSearchParams({ name, id: file.id })
    : new URLSearchParams({ name, source: "host", area: file.area, path: file.path });
  return { path: `${handler.appPath}?${params}`, program: handler.id };
}

export function useFileOpener() {
  const disabled = useDisabledApps();
  return useCallback((file: FileTarget, selected?: FileHandler) => resolveFileOpen(file, disabled, selected), [disabled]);
}

export function fileOpenMessage(error: OpenError, t: ReturnType<typeof useI18n>["t"]) {
  return error.program
    ? t("files.programMissing", { name: error.name, program: error.program })
    : t("files.noAssociation", { name: error.name, type: error.extension ? "." + error.extension : t("files.noExtension") });
}
