import type { useI18n } from "../../i18n";

type Translate = ReturnType<typeof useI18n>["t"];

export type FolderIconKind =
  | "desktop"
  | "documents"
  | "download"
  | "music"
  | "pictures"
  | "shared"
  | "templates"
  | "videos";

export const STANDARD_FOLDERS = [
  { id: "desktop", path: "Desktop", labelKey: "files.folder.desktop", icon: "desktop" },
  { id: "documents", path: "Documents", labelKey: "files.folder.documents", icon: "documents" },
  { id: "downloads", path: "Downloads", labelKey: "files.folder.download", icon: "download" },
  { id: "music", path: "Music", labelKey: "files.folder.music", icon: "music" },
  { id: "pictures", path: "Pictures", labelKey: "files.folder.pictures", icon: "pictures" },
  { id: "shared", path: "Shared", labelKey: "files.folder.shared", icon: "shared" },
  { id: "templates", path: "Templates", labelKey: "files.folder.templates", icon: "templates" },
  { id: "videos", path: "Videos", labelKey: "files.folder.videos", icon: "videos" },
] as const satisfies readonly { id: string; path: string; labelKey: "files.folder.desktop" | "files.folder.documents" | "files.folder.download" | "files.folder.music" | "files.folder.pictures" | "files.folder.shared" | "files.folder.templates" | "files.folder.videos"; icon: FolderIconKind }[];

const LABEL_KEYS = {
  desktop: "files.folder.desktop",
  desktopcap: "files.folder.desktop",
  documents: "files.folder.documents",
  download: "files.folder.download",
  downloads: "files.folder.download",
  music: "files.folder.music",
  pictures: "files.folder.pictures",
  shared: "files.folder.shared",
  public: "files.folder.shared",
  templates: "files.folder.templates",
  videos: "files.folder.videos",
} as const;

const ICON_KINDS: Record<string, FolderIconKind> = {
  desktop: "desktop",
  documents: "documents",
  downloads: "download",
  download: "download",
  music: "music",
  pictures: "pictures",
  shared: "shared",
  public: "shared",
  templates: "templates",
  videos: "videos",
};

function normalizedName(name: string): string {
  return name.trim().toLowerCase();
}

export function folderDisplayName(name: string, t: Translate, friendly = true): string {
  if (!friendly) return name;
  const key = LABEL_KEYS[normalizedName(name) as keyof typeof LABEL_KEYS];
  return key ? t(key) : name;
}

export function folderIconKind(name: string): FolderIconKind | null {
  return ICON_KINDS[normalizedName(name)] ?? null;
}
