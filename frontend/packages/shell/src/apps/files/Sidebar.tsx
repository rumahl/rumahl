import { GridIcon, SettingsIcon } from "../../icons";
import { useI18n } from "../../i18n";
import { useFriendlyFolderNames } from "../../preferences/friendly-folder-names";
import { folderDisplayName, folderIconKind, STANDARD_FOLDERS } from "./folderNames";
import { FolderArtwork, FolderTypeIcon, LinkIcon } from "./icons";
import { freshHost, freshStore, ROOT, type HostArea, type Nav } from "./types";

export function Sidebar({ nav, advanced, onNavigate, onOpenDesktop, onOpenHomeFolder, inert = false, shortcuts }: {
  nav: Nav;
  advanced: boolean;
  onNavigate: (next: Nav) => void;
  onOpenDesktop?: () => void;
  /** Opens a standard home folder through the stable personal-store view. */
  onOpenHomeFolder?: (path: string) => void;
  inert?: boolean;
  /** Picker variant: the personal folder shortcuts shown instead of host roots. */
  shortcuts?: readonly { key: string; name: string }[];
}) {
  const { t } = useI18n();
  const [friendlyNames] = useFriendlyFolderNames();
  const isDesktop = nav.place.kind === "desktop";
  const isHost = (area: HostArea) => nav.place.kind === "host" && nav.place.area === area;
  const item = (active: boolean) => `files-nav${active ? " is-active" : ""}`;
  const picker = shortcuts !== undefined;
  const storeCrumb = nav.place.kind === "store" ? nav.trail.at(-1)?.id : undefined;
  const activeFolder = (path: string) => {
    if (path.toLowerCase() === "desktop") {
      if (isDesktop) return true;
      if (nav.place.kind === "host" && nav.place.area === "home") return nav.segments[0]?.toLowerCase() === "desktop";
      if (nav.place.kind === "store") return nav.trail.slice(1)[0]?.name.toLowerCase() === "desktop";
      return false;
    }
    if (path === "Shared") return isHost("shared") || (nav.place.kind === "host" && nav.place.area === "home" && nav.segments[0] === "Shared") || (nav.place.kind === "store" && nav.trail.slice(1)[0]?.name === "Shared");
    if (nav.place.kind === "host" && nav.place.area === "home") return nav.segments[0] === path;
    if (nav.place.kind === "store") return nav.trail.slice(1)[0]?.name === path;
    return false;
  };
  const openFolder = (path: string) => {
    if (path.toLowerCase() === "desktop") {
      onOpenDesktop?.();
      return;
    }
    if (path === "Shared") {
      onNavigate(freshHost("shared"));
      return;
    }
    if (onOpenHomeFolder) {
      onOpenHomeFolder(path);
      return;
    }
    onNavigate({ ...freshHost("home"), segments: [path] });
  };
  return <aside className="files-app__sidebar" aria-label={t("files.locations")} inert={inert}>
    <h2 className="visually-hidden">{t("files.locations")}</h2>
    <nav aria-label={t("files.locations")}>
      <h3 className="files-app__heading">{t("files.personalGroup")}</h3>
      {picker
        ? shortcuts!.map((shortcut) => {
            const kind = folderIconKind(shortcut.name);
            return <button type="button" key={shortcut.key} className={item(nav.place.kind === "store" && storeCrumb === shortcut.key)}
              aria-current={nav.place.kind === "store" && storeCrumb === shortcut.key ? "page" : undefined}
              onClick={() => onNavigate({ ...freshStore(), trail: [ROOT, { id: shortcut.key, name: shortcut.name }] })}>
              {kind ? <FolderTypeIcon kind={kind} className="files-nav__icon" /> : <FolderArtwork className="files-nav__icon files-nav__icon--art" />}
              <span className="files-nav__label">{folderDisplayName(shortcut.name, t, friendlyNames)}</span>
              {kind === "shared" ? <LinkIcon className="files-nav__link-badge" /> : null}
            </button>;
          })
        : <>
            {STANDARD_FOLDERS.map((folder) => <button type="button" key={folder.id} className={item(activeFolder(folder.path))}
              aria-current={activeFolder(folder.path) ? "page" : undefined} onClick={() => openFolder(folder.path)}>
              <FolderTypeIcon kind={folder.icon} className="files-nav__icon" />
              <span className="files-nav__label">{folderDisplayName(folder.path, t, friendlyNames)}</span>
              {folder.icon === "shared" ? <LinkIcon className="files-nav__link-badge" /> : null}
            </button>)}
            {advanced
              ? <>
                  <div className="files-nav__section-heading"><h3 className="files-app__heading">{t("files.deviceGroup")}</h3></div>
                  <button type="button" className={item(isHost("apps"))} aria-current={isHost("apps") ? "page" : undefined} onClick={() => onNavigate(freshHost("apps"))}>
                    <GridIcon className="files-nav__icon" /><span className="files-nav__label">{t("files.applications")}</span>
                  </button>
                  <button type="button" className={item(isHost("system"))} aria-current={isHost("system") ? "page" : undefined} onClick={() => onNavigate(freshHost("system"))}>
                    <SettingsIcon className="files-nav__icon" /><span className="files-nav__label">{t("files.system")}</span>
                  </button>
                </>
              : null}
          </>}
    </nav>
  </aside>;
}
