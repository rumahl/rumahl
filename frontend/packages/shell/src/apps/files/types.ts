import type { ReactNode } from "react";

export type HostArea = "apps" | "system" | "home" | "shared";
export type Place = { kind: "root" } | { kind: "users" } | { kind: "store" } | { kind: "host"; area: HostArea } | { kind: "desktop" };

export interface StoreCrumb {
  id: string;
  name: string;
}
export interface Nav {
  place: Place;
  trail: StoreCrumb[];
  segments: string[];
}
export interface Item {
  key: string;
  name: string;
  /** Friendly label when the backing path name is an identifier. */
  label?: string;
  directory: boolean;
  /** Shortcut/link shown as a link while still opening its target folder. */
  link?: boolean;
  size: number;
  /** Direct children for directories. */
  children?: number;
  modified: number;
  created?: number;
  accessed?: number;
  mode?: number;
  host: boolean;
  /** Desktop app shortcut: opens this path. */
  appPath?: string;
  /** Host application package or desktop app shortcut. */
  app?: boolean;
  /** Desktop app-collection folder: drill into its member apps. */
  appFolder?: boolean;
  /** Pre-rendered icon (e.g. an app icon for a shortcut). */
  icon?: ReactNode;
}

export const ROOT: StoreCrumb = { id: "root", name: "" };

export const freshRoot = (): Nav => ({ place: { kind: "root" }, trail: [], segments: [] });
export const freshUsers = (): Nav => ({ place: { kind: "users" }, trail: [], segments: [] });
export const freshStore = (): Nav => ({ place: { kind: "store" }, trail: [ROOT], segments: [] });
export const freshHost = (area: HostArea): Nav => ({ place: { kind: "host", area }, trail: [ROOT], segments: [] });
export const freshDesktop = (): Nav => ({ place: { kind: "desktop" }, trail: [], segments: [] });

export function placeLabelKey(place: Place): "files.osRoot" | "files.userRoot" | "files.root" | "files.applications" | "files.system" | "files.home" | "files.folder.shared" | "files.desktop" {
  if (place.kind === "root") return "files.osRoot";
  if (place.kind === "users") return "files.userRoot";
  if (place.kind === "store") return "files.root";
  if (place.kind === "desktop") return "files.desktop";
  if (place.area === "apps") return "files.applications";
  if (place.area === "shared") return "files.folder.shared";
  return place.area === "home" ? "files.home" : "files.system";
}
