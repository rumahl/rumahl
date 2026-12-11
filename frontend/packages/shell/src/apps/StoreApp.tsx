import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AppNavLayout, Button, IconButton, RumahlInputGroup, RumahlModal, SidenavItem, SidenavSection, type MobileIslandNavItem } from "@rumahl/ui/components";
import { LoadingStatus } from "../components/LoadingStatus";
import { MobileNavBar } from "../components/MobileNavBar";
import { ArrowIcon, ArrowLeftIcon, CheckIcon, GridIcon, RefreshIcon, SearchIcon, SettingsIcon, ShieldIcon, SparkIcon, StoreIcon, WindowStackIcon } from "../icons";
import { useAppTopbarHost } from "../components/ProtectedWindow";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { APP_ID, appPath } from "../routing/paths";
import { useWindowLocation } from "../routing/window-location";
import { useAppCatalog, CATALOG_REFRESH_EVENT } from "./AppCatalog";
import { browserProfile } from "../preferences/storage";
import { useThemeTuning } from "../preferences/theme-tuning";
import { importPackage, type InstalledApp } from "./client";
import { useFeature } from "../features/ShellFeatures";
import { OFFICIAL_STORE_INDEX_URL, fetchStoreIndex, fetchStorePackage, formatCertificateFingerprint, storeImageUrl, storeSourceKind, trustStoreCertificate, UntrustedCertificateError, useStoreSources, type StoreAppEntry, type StoreAppLine, type StoreAppRelease, type StoreEditorial, type StoreEditorialCollection, type StoreEditorialFeature, type StoreSource, type StoreThemeEntry } from "../store/sources";
import { SourceKindTag } from "../store/SourceKindTag";
import { searchStoreApps } from "../store/search";
import { showToast } from "../shell/toasts";
import { CategoryGlyph, StoreIconImage, categoryTone } from "./store-art";
import { MarkdownDocument } from "./editor/markdown";

interface SourceState {
  status: "loading" | "ready" | "error";
  apps: readonly StoreAppEntry[];
  themes: readonly StoreThemeEntry[];
  editorial: StoreEditorial | null;
}

type StoreView = "discover" | "all" | "library" | "categories" | "sources" | "search";

const entryKey = (entry: StoreAppEntry) => `${entry.sourceId}:${entry.id}`;

function versionParts(value: string): number[] {
  return value.split(".").slice(0, 3).map((part) => {
    const number = Number.parseInt(part, 10);
    return Number.isFinite(number) ? number : 0;
  });
}

function isNewerVersion(next: string, current: string): boolean {
  const left = versionParts(next);
  const right = versionParts(current);
  for (let index = 0; index < 3; index += 1) {
    const difference = (left[index] ?? 0) - (right[index] ?? 0);
    if (difference !== 0) return difference > 0;
  }
  return false;
}

function defaultLine(version: string): string {
  const parts = versionParts(version);
  if (parts.length >= 2 && (parts[0] ?? 0) >= 2000) return `${parts[0]}.${parts[1]}`;
  return String(parts[0] ?? 0);
}

function updateKindFor(installed: string, target: string, installedLine: string, targetLine: string): "major" | "minor" | "patch" {
  if (installedLine !== targetLine) return "major";
  const a = versionParts(installed);
  const b = versionParts(target);
  if ((a[0] ?? 0) !== (b[0] ?? 0)) return "major";
  if ((a[1] ?? 0) !== (b[1] ?? 0)) return "minor";
  return "patch";
}

function lineUpdate(entry: StoreAppEntry, installedVersion: string): {release: StoreAppRelease; kind: "major" | "minor" | "patch"} | null {
  const installed = entry.versionHistory.find((release) => release.version === installedVersion);
  const installedLine = installed?.line ?? defaultLine(installedVersion);
  const installedChannel = installed?.channel ?? "stable";
  const maintained = entry.releaseLines.filter((line) => line.maintained !== false);
  const line = maintained.find((candidate) => candidate.id === installedLine && candidate.channel === installedChannel && candidate.status !== "eol")
    ?? entry.releaseLines.find((candidate) => candidate.recommended)
    ?? entry.releaseLines.find((candidate) => candidate.version === entry.version);
  if (!line || !isNewerVersion(line.version, installedVersion)) return null;
  return {
    release: {
      version: line.version,
      releaseNotes: entry.versionHistory.find((release) => release.version === line.version)?.releaseNotes ?? "",
      ...(line.packageUrl ? {packageUrl: line.packageUrl} : {}),
      ...(entry.signed === true ? {signed: true} : {}),
      ...(line.security ? {security: line.security} : {}),
      line: line.id,
      channel: line.channel,
    },
    kind: updateKindFor(installedVersion, line.version, installedLine, line.id),
  };
}

function AppArtwork({ id, title, iconUrl, large = false }: { id: string; title: string; iconUrl?: string | null | undefined; large?: boolean }) {
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [iconUrl]);
  const initial = title.trim().slice(0, 1).toLocaleUpperCase() || "·";
  return <span className={`store-art${large ? " store-art--large" : ""}`} data-app={id} aria-hidden="true">
    {iconUrl && !failed
      ? <StoreIconImage src={storeImageUrl(iconUrl)} onError={() => setFailed(true)} />
      : <span className="store-art__glyph">{initial}</span>}
  </span>;
}

function ratingLabel(value: number): string {
  return `★ ${value.toFixed(1)}`;
}

function downloadsLabel(locale: string, value: number): string {
  return new Intl.NumberFormat(locale, { notation: "compact", maximumFractionDigits: 1 }).format(value);
}

function publisherLabel(entry: StoreAppEntry): string {
  return entry.publisher.trim() || entry.sourceName;
}

function publisherKey(entry: StoreAppEntry): string {
  return entry.publisher.trim().toLocaleLowerCase();
}

function StoreAction({ entry, app, installing, busy, onInstall, onOpen, compact = false }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onInstall: (entry: StoreAppEntry, release?: StoreAppRelease) => void;
  onOpen: (app: InstalledApp) => void;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const { live } = useShell();
  const demo = Boolean(live?.demo);
  const size = compact ? "sm" : "md";
  const variant = compact ? "secondary" : "primary";
  const update = app ? lineUpdate(entry, app.version) : null;
  if (app && update && !demo) return <Button variant={variant} size={size} loading={installing} disabled={busy} onClick={() => onInstall(entry, update.release)}>{update.kind === "major" ? t("store.majorUpgrade") : t("store.update")}</Button>;
  if (app) return <Button variant={variant} size={size} rightIcon={<ArrowIcon />} onClick={() => onOpen(app)}>{t("store.open")}</Button>;
  if (demo) return <span className="store-demo-action">{t("store.demoOnly")}</span>;
  return <Button variant={variant} size={size} loading={installing} disabled={busy} onClick={() => onInstall(entry)}>{installing ? t("store.installing") : t("store.install")}</Button>;
}

function StoreShot({ entry, className, alt = "" }: { entry: StoreAppEntry; className: string; alt?: string }) {
  const [failed, setFailed] = useState(false);
  const screenshot = entry.screenshots[0];
  useEffect(() => setFailed(false), [screenshot]);
  return screenshot && !failed
    ? <img className={className} src={storeImageUrl(screenshot)} alt={alt} loading="lazy" onError={() => setFailed(true)} />
    : <span className={`${className} is-fallback`} aria-hidden="true"><AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large /></span>;
}

function StoreSectionHead({ kicker, title, action }: { kicker?: string | undefined; title: string; action?: ReactNode }) {
  return <header className="store-section-head">
    <div>{kicker ? <p className="store-kicker">{kicker}</p> : null}<h2>{title}</h2></div>
    {action}
  </header>;
}

function StoreCategoryCard({ category, apps, lead, index, onSelect }: {
  category: string;
  apps: readonly StoreAppEntry[];
  lead: StoreAppEntry | undefined;
  index: number;
  onSelect: (category: string) => void;
}) {
  const { t } = useI18n();
  return <button type="button" className={`store-category-card store-category-card--${index % 5}`} onClick={() => onSelect(category)}>
    {lead ? <StoreShot entry={lead} className="store-category-card__art" /> : <span className="store-category-card__art is-fallback" aria-hidden="true" />}
    <span className="store-category-card__scrim" aria-hidden="true" />
    <span className="store-category-card__inner">
      <span className="store-category-card__top"><span>{t("store.collection")}</span><span className="store-category-card__arrow"><ArrowIcon aria-hidden="true" /></span></span>
      <span className="store-category-card__title">{category}</span>
      <span className="store-category-card__bottom"><span className="store-category-card__icons">{apps.slice(0, 2).map((entry) => <AppArtwork key={entryKey(entry)} id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />)}</span>{t("store.sourceApps", { count: apps.length })}</span>
    </span>
  </button>;
}

function StoreGridCard({ entry, app, installing, busy, onDetails, onInstall, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t, locale } = useI18n();
  return <article className="store-grid-card">
    <button type="button" className="store-grid-card__media" onClick={() => onDetails(entry)} aria-label={entry.title}>
      <StoreShot entry={entry} className="store-grid-card__shot" alt={entry.title} />
    </button>
    <div className="store-grid-card__body">
      <div className="store-grid-card__head">
        <button type="button" className="store-grid-card__identity" onClick={() => onDetails(entry)}>
          <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
          <span className="store-grid-card__title"><strong>{entry.title}</strong><small>{entry.sourceName}</small></span>
        </button>
        <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} compact />
      </div>
      <p className="store-grid-card__summary">{entry.summary || t("store.noDescription")}</p>
      <div className="store-grid-card__meta">
        {entry.rating !== null ? <span className="store-rating">{ratingLabel(entry.rating)}</span> : null}
        {entry.downloads !== null ? <span>{downloadsLabel(locale, entry.downloads)}</span> : null}
        {entry.categories[0] ? <span className="store-tag">{entry.categories[0]}</span> : null}
        {app ? <span className="store-pill">{t("store.installedShort")}</span> : null}
      </div>
    </div>
  </article>;
}

function StoreLightbox({ title, images, index, onIndexChange, onClose, returnFocus }: {
  title: string;
  images: readonly { src: string; alt: string }[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  returnFocus?: HTMLElement | null;
}) {
  const { t } = useI18n();
  const titleId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const previousFocus = useRef<HTMLElement | null>(returnFocus ?? (typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const [zoomed, setZoomed] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const current = images[index];
  const storeApp = typeof document === "undefined" ? null : document.querySelector<HTMLElement>(".store-app");
  const host = storeApp?.closest<HTMLElement>(".shell-window") ?? storeApp;
  const move = (next: number) => {
    setZoomed(false);
    setFailed(null);
    onIndexChange((next + images.length) % images.length);
  };
  useEffect(() => {
    const frame = host?.querySelectorAll<HTMLElement>(".shell-window__titlebar, .shell-window__content") ?? [];
    frame.forEach((element) => element.setAttribute("inert", ""));
    closeButton.current?.focus();
    return () => {
      frame.forEach((element) => element.removeAttribute("inert"));
      if (previousFocus.current?.isConnected) previousFocus.current.focus();
    };
  }, [host]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        event.preventDefault();
        move(index + (event.key === "ArrowLeft" ? -1 : 1));
        return;
      }
      if (event.key !== "Tab") return;
      const focusable = [...(panel.current?.querySelectorAll<HTMLElement>("button, [tabindex]:not([tabindex='-1'])") ?? [])];
      if (focusable.length === 0) return;
      const first = focusable[0]!;
      const last = focusable[focusable.length - 1]!;
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [index, images.length, onClose]);
  if (!current || !host) return null;
  return createPortal(<div className="store-lightbox" role="dialog" aria-modal="true" aria-labelledby={titleId} onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
    <div className="store-lightbox__backdrop" aria-hidden="true"><img key={`backdrop:${current.src}`} src={current.src} alt="" /></div>
    <div className="store-lightbox__surface" ref={panel}>
      <header className="store-lightbox__head">
        <div className="store-lightbox__identity">
          <span>{t("store.screenshots")}</span>
          <h2 id={titleId}>{title}</h2>
        </div>
        <div className="store-lightbox__tools">
          <span className="store-lightbox__count" aria-live="polite">{index + 1} / {images.length}</span>
          <button type="button" className="store-lightbox__tool" aria-pressed={zoomed} onClick={() => setZoomed(!zoomed)}>{zoomed ? t("store.zoomOut") : t("store.zoomIn")}</button>
          <button type="button" className="store-lightbox__close" ref={closeButton} aria-label={t("store.close")} onClick={onClose}>×</button>
        </div>
      </header>
      <div className="store-lightbox__stage" data-zoomed={zoomed || undefined} onDoubleClick={() => setZoomed(!zoomed)}>
        {failed === current.src
          ? <p role="status">{t("store.imageUnavailable")}</p>
          : <img key={current.src} src={current.src} alt={current.alt} onError={() => setFailed(current.src)} />}
        {images.length > 1 ? <>
          <button type="button" className="store-lightbox__nav store-lightbox__nav--prev" aria-label={t("store.previousImage")} onClick={() => move(index - 1)}><ArrowLeftIcon /></button>
          <button type="button" className="store-lightbox__nav store-lightbox__nav--next" aria-label={t("store.nextImage")} onClick={() => move(index + 1)}><ArrowIcon /></button>
        </> : null}
      </div>
      <footer className="store-lightbox__footer">
        <p className="store-lightbox__caption" aria-live="polite">{current.alt}</p>
        {images.length > 1 ? <div className="store-lightbox__thumbnails">{images.map((image, thumbIndex) => <button type="button" key={`${image.src}:${thumbIndex}`} aria-label={image.alt} aria-pressed={thumbIndex === index} onClick={() => move(thumbIndex)}><img src={image.src} alt="" loading="lazy" /></button>)}</div> : null}
      </footer>
    </div>
  </div>, host);
}

function StoreDeveloper({ developer, entries, backLabel, installing, busy, installed, onBack, onDetails, onInstall, onOpen }: {
  developer: string;
  entries: readonly StoreAppEntry[];
  backLabel: string;
  installing: string | null;
  busy: boolean;
  installed: (entry: StoreAppEntry) => InstalledApp | undefined;
  onBack: () => void;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t } = useI18n();
  const lead = entries.find((entry) => entry.screenshots.length > 0) ?? entries[0];
  const sourceCount = new Set(entries.map((entry) => entry.sourceName)).size;
  const initial = developer.trim().slice(0, 1).toLocaleUpperCase() || "·";
  return <div className="store-developer-page">
    <div className="store-detail-bar">
      <Button variant="ghost" size="sm" leftIcon={<ArrowLeftIcon />} onClick={onBack}>{t("store.backTo", { place: backLabel })}</Button>
      <span>{t("store.developer")}</span>
    </div>

    <header className="store-developer-hero">
      {lead ? <div className="store-developer-hero__backdrop" aria-hidden="true"><StoreShot entry={lead} className="store-developer-hero__bg" /></div> : null}
      <span className="store-developer-hero__scrim" aria-hidden="true" />
      <div className="store-developer-hero__identity">
        <span className="store-developer-hero__mark" aria-hidden="true">{initial}</span>
        <div>
          <p className="store-kicker">{t("store.developer")}</p>
          <h1>{developer}</h1>
          <p>{t("store.appCount", { count: entries.length })} <span>·</span> {t("store.sourceCount", { count: sourceCount })}</p>
        </div>
      </div>
    </header>

    <section className="store-developer-apps">
      <div className="store-section-head">
        <div><p className="store-kicker">{t("store.catalog")}</p><h2>{t("store.appsByDeveloper", { developer })}</h2></div>
        <span>{t("store.appCount", { count: entries.length })}</span>
      </div>
      <p className="store-developer-help">{t("store.developerHelp")}</p>
      <div className="store-grid store-developer-grid">
        {entries.map((entry) => <StoreGridCard key={entryKey(entry)} entry={entry} app={installed(entry)} installing={installing === entryKey(entry)} busy={busy} onDetails={onDetails} onInstall={onInstall} onOpen={onOpen} />)}
      </div>
    </section>
  </div>;
}

const NETWORK_PERMISSION = {
  container: {
    title: "Full network access",
    summary: "The container gets a normal bridge network: LAN and internet, not a brokered origin list.",
    can: ["Reach LAN devices and internet hosts the platform can route to.", "Use protocols that need raw sockets, multicast or non-HTTP ports."],
    cannot: ["Read host files, devices or secrets outside its sandbox.", "Reach another app's container network."]
  },
  native: {
    title: "Full network access",
    summary: "Native apps share the host network namespace, so the OS cannot bound their destinations. Only enable native apps you trust.",
    can: ["Reach LAN devices, internet hosts and other apps' container addresses.", "Use any protocol the host can route."],
    cannot: ["Read host files or secrets outside the native sandbox.", "Ask for a narrower network scope; native apps are all-or-nothing."]
  },
  web: {
    title: "Network access",
    summary: "The OS performs HTTP(S) requests for this app to origins you approve for this installation. Nothing connects directly.",
    can: ["Reach websites and local services you explicitly allow.", "Send requests through the platform broker with the app's identity."],
    cannot: ["Open raw sockets, scan the network or read cookies, tokens or secret plaintext.", "Reach an origin you did not approve."]
  }
} as const;

function StorePermissionCard({ id, runtime }: { id: string; runtime?: string | undefined }) {
  const { t } = useI18n();
  const known = id === "com.rumahl.os.network";
  const detail = known
    ? NETWORK_PERMISSION[runtime === "native" ? "native" : runtime === "web" ? "web" : "container"]
    : { title: id.replace(/^com\.rumahl\.os\./, "").replace(/[._-]+/g, " "), summary: t("store.permissionsHelp"), can: [] as string[], cannot: [] as string[] };
  return <article className="store-permission-card">
    <header className="store-permission-card__head">
      <strong>{detail.title}</strong>
      {detail.title !== id ? <code>{id}</code> : null}
    </header>
    <p>{detail.summary}</p>
    {detail.can.length ? <div className="store-permission-card__columns">
      <div>
        <span className="store-permission-card__label store-permission-card__label--can">{t("store.permissionCan")}</span>
        <ul>{detail.can.map((item) => <li key={item}>{item}</li>)}</ul>
      </div>
      <div>
        <span className="store-permission-card__label store-permission-card__label--cannot">{t("store.permissionCannot")}</span>
        <ul>{detail.cannot.map((item) => <li key={item}>{item}</li>)}</ul>
      </div>
    </div> : null}
  </article>;
}

function StoreDetail({ entry, app, source, more, installing, busy, backLabel, initialVersion, onSource, onBack, onBrowseAll, onCategory, onDetails, onDeveloper, onInstall, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  source: StoreSource | undefined;
  more: readonly StoreAppEntry[];
  installing: boolean;
  busy: boolean;
  backLabel: string;
  initialVersion?: string | null;
  onSource: () => void;
  onBack: () => void;
  onBrowseAll: () => void;
  onCategory: (category: string) => void;
  onDetails: (entry: StoreAppEntry) => void;
  onDeveloper: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry, release?: StoreAppRelease) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t, locale } = useI18n();
  const { live } = useShell();
  const demo = Boolean(live?.demo);
  const releaseDate = useMemo(
    () => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeZone: "UTC" }),
    [locale],
  );
  const sourceKind = storeSourceKind(source);
  const sourceKindLabel = sourceKind === "official" ? t("store.officialStore") : t("store.communityStore");
  const [shotIndex, setShotIndex] = useState<number | null>(null);
  const [shotSlide, setShotSlide] = useState(0);
  const [versionsOpen, setVersionsOpen] = useState(false);
  const [versionQuery, setVersionQuery] = useState("");
  const [versionLine, setVersionLine] = useState("all");
  const [versionKind, setVersionKind] = useState<"all" | "security" | "current">("all");
  const shotOpener = useRef<HTMLButtonElement | null>(null);
  const shotsTrack = useRef<HTMLDivElement | null>(null);
  useEffect(() => { setShotIndex(null); setShotSlide(0); }, [entry]);
  const closeShot = () => {
    setShotIndex(null);
    requestAnimationFrame(() => shotOpener.current?.focus());
  };
  const wash = entry.screenshots[0] ? storeImageUrl(entry.screenshots[0]) : entry.iconUrl ? storeImageUrl(entry.iconUrl) : null;
  const versionId = useId();
  const runtimeLabel = entry.runtime === "container"
    ? t("store.runtimeContainer")
    : entry.runtime === "native"
      ? t("store.runtimeNative")
      : entry.runtime === "web"
        ? t("store.runtimeWeb")
        : t("store.runsLocally");
  const lifecycleLabel = entry.lifecycle === "always-on"
    ? t("store.alwaysOn")
    : entry.lifecycle === "on-demand"
      ? t("store.onDemand")
      : "—";
  const related = [...more]
    .filter((item) => entryKey(item) !== entryKey(entry))
    .sort((left, right) =>
      Number(right.categories.some((category) => entry.categories.includes(category))) -
      Number(left.categories.some((category) => entry.categories.includes(category))) ||
      left.title.localeCompare(right.title))
    .slice(0, 3);
  const goToShot = (next: number) => {
    const clamped = Math.max(0, Math.min(next, entry.screenshots.length - 1));
    setShotSlide(clamped);
    const track = shotsTrack.current;
    const slide = track?.querySelector<HTMLElement>(".store-shots__slide");
    if (!track || !slide) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    track.scrollTo({ left: clamped * slide.offsetWidth, behavior: reduced ? "auto" : "smooth" });
  };
  const onShotsScroll = () => {
    const track = shotsTrack.current;
    const slide = track?.querySelector<HTMLElement>(".store-shots__slide");
    if (!track || !slide?.offsetWidth) return;
    const next = Math.round(track.scrollLeft / slide.offsetWidth);
    setShotSlide(Math.max(0, Math.min(next, entry.screenshots.length - 1)));
  };
  const lineRelease = (line: StoreAppLine): StoreAppRelease => {
    const source = entry.versionHistory.find((release) => release.version === line.version);
    return {
      version: line.version,
      releaseNotes: source?.releaseNotes ?? "",
      ...(source?.releaseNotesUrl ? {releaseNotesUrl: source.releaseNotesUrl} : {}),
      ...(line.packageUrl ? {packageUrl: line.packageUrl} : {}),
      ...(entry.signed === true ? {signed: true} : {}),
      ...(line.security ? {security: line.security} : {}),
      line: line.id,
      channel: line.channel,
    };
  };
  const maintainedLines = entry.releaseLines.filter((line) => line.maintained !== false);
  const versionLineLabels = new Map(entry.releaseLines.map((line) => [line.id, line.label]));
  const versionLineCounts = new Map<string, number>();
  for (const release of entry.versionHistory) {
    const line = release.line ?? defaultLine(release.version);
    versionLineCounts.set(line, (versionLineCounts.get(line) ?? 0) + 1);
  }
  const versionLineOptions = [...versionLineCounts.entries()]
    .sort(([left], [right]) => right.localeCompare(left, "en", {numeric: true}))
    .map(([id, count]) => ({
      id,
      label: versionLineLabels.get(id) ?? (id.includes(".") ? id : `${id}.x`),
      count,
    }));
  const versionNeedle = versionQuery.trim().toLowerCase();
  const filteredVersions = entry.versionHistory.filter((release) => {
    const line = release.line ?? defaultLine(release.version);
    if (versionLine !== "all" && line !== versionLine) return false;
    if (versionKind === "security" && !release.security) return false;
    if (versionKind === "current" && release.version !== entry.version) return false;
    if (!versionNeedle) return true;
    return `${release.version} ${line} ${release.security?.advisory ?? ""} ${release.releaseNotes}`.toLowerCase().includes(versionNeedle);
  });
  const versionRow = (release: StoreAppRelease) => <li key={release.version} data-requested={initialVersion === release.version ? "true" : undefined}>
    <div className="store-version-list__head">
      <strong>v{release.version}</strong>
      {release.version === entry.version ? <span className="store-tag">{t("store.versionCurrent")}</span> : null}
      {release.line && (maintainedLines.length > 1 || (release.channel && release.channel !== "stable"))
        ? <span className="store-tag">{release.channel && release.channel !== "stable" ? `${release.channel} · ` : ""}{release.line}</span>
        : null}
      {release.security ? <span className="store-tag store-tag--security" title={release.security.advisory ?? ""}>{t("store.securityPatch")}</span> : null}
      {release.publishedAt ? <time dateTime={release.publishedAt}>{releaseDate.format(new Date(release.publishedAt))}</time> : null}
    </div>
    {release.releaseNotes
      ? <MarkdownDocument source={release.releaseNotes} className="store-markdown store-markdown--compact" />
      : <p>{t("store.versionNoNotes")}</p>}
    {release.releaseNotesUrl
      ? <a className="store-version-list__notes" href={release.releaseNotesUrl} target="_blank" rel="noreferrer">{t("store.versionFullNotes")}</a>
      : null}
    <div className="store-version-list__actions">
      {demo
        ? <span>{t("store.demoOnly")}</span>
        : <>
          {release.packageUrl ? <a href={release.packageUrl} target="_blank" rel="noreferrer">{t("store.versionDownload")}</a> : <span>{t("store.versionUnavailable")}</span>}
          <Button variant="secondary" size="sm" disabled={!release.packageUrl || busy} onClick={() => onInstall(entry, release)}>{t("store.versionInstall", { version: release.version })}</Button>
        </>}
    </div>
  </li>;

  return <div className="store-detail-page">
    {wash ? <div className="store-detail-wash" aria-hidden="true"><img src={wash} alt="" /></div> : null}
    <div className="store-detail-bar">
      <Button variant="ghost" size="sm" leftIcon={<ArrowLeftIcon />} onClick={onBack}>{t("store.backTo", { place: backLabel })}</Button>
      <nav className="store-breadcrumb" aria-label={t("store.title")}>
        <span>{t("store.title")}</span><span>/</span><span>{t("store.allApps")}</span><span>/</span><span>{entry.title}</span>
      </nav>
      <Button variant="ghost" size="sm" onClick={onSource}>{entry.sourceName}<ArrowIcon aria-hidden="true" /></Button>
    </div>

    <article className="store-detail store-detail--app" data-app-accent data-tone={categoryTone(entry.categories[0])}>
      <header className="store-app-head store-app-head--artwork">
        {wash ? <img className="store-app-head__wash" src={wash} alt="" /> : null}
        <div className="store-app-head__identity">
          <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large />
          <div className="store-app-head__copy">
            <div className="store-app-head__eyebrow">
              <span>{entry.categories[0] ?? t("store.category")}</span>
              <span>·</span>
              {entry.signed ? <><CheckIcon aria-hidden="true" /><span>{t("store.signed")}</span></> : <span>{sourceKindLabel}</span>}
              {entry.developerVerified ? <><span>·</span><span>{t("store.verified")}</span></> : null}
            </div>
            <h1>{entry.title}</h1>
            <p className="store-app-head__tagline">{entry.summary || t("store.noDescription")}</p>
          </div>
          <div className="store-app-head__actions">
            <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} />
            <Button variant="secondary" size="md" onClick={() => onDeveloper(entry)}>{publisherLabel(entry)}<ArrowIcon aria-hidden="true" /></Button>
          </div>
        </div>
      </header>

      <dl className="store-app-metadata" aria-label={t("store.appDetails")}>
        <div><dt>{t("store.labelVersion")}</dt><dd>v{entry.version}</dd></div>
        <div><dt>{t("store.category")}</dt><dd>{entry.categories[0]
          ? <button type="button" className="store-link-button" onClick={() => onCategory(entry.categories[0]!)}>{entry.categories[0]}</button>
          : "—"}</dd></div>
        <div><dt>{t("store.runtime")}</dt><dd>{runtimeLabel}</dd></div>
        <div><dt>{t("store.developer")}</dt><dd>{entry.developer
          ? <button type="button" className="store-link-button" onClick={() => onDeveloper(entry)}>{entry.developer}</button>
          : publisherLabel(entry)}</dd></div>
        <div><dt>{t("store.signed")}</dt><dd>{entry.signed ? t("store.signedBy", { name: entry.publisher || entry.sourceName }) : t("store.unsigned")}</dd></div>
        <div><dt>{t("store.maintainedBy")}</dt><dd>{entry.submittedBy
          ? <>{`@${entry.submittedBy}`} <a href={`https://github.com/${encodeURIComponent(entry.submittedBy)}`} target="_blank" rel="noreferrer">GitHub</a></>
          : "—"}</dd></div>
        <div><dt>{t("store.compatibility")}</dt><dd>{t("store.rumahlOs")}</dd></div>
      </dl>

      {entry.screenshots.length ? <>
        <h2 className="store-shots__title">{t("store.screenshots")}</h2>
        <div className="store-shots" data-count={entry.screenshots.length} data-aspect={entry.screenshotAspect}>
          <div className="store-shots__track" ref={shotsTrack} onScroll={onShotsScroll}>
            {entry.screenshots.map((shot, index) => <div className="store-shots__slide" key={shot}>
              <button
                type="button"
                className="store-shots__visual"
                onClick={(event) => { shotOpener.current = event.currentTarget; setShotIndex(index); }}
                aria-label={t("store.screenshotAlt", { title: entry.title, index: index + 1 })}
              ><img src={storeImageUrl(shot)} alt="" loading="lazy" /></button>
            </div>)}
          </div>
        </div>
        {entry.screenshots.length > 1 ? <div className="store-carousel-controls store-shots__controls">
          <div className="store-carousel-dots" aria-label={t("store.screenshots")}>
            {entry.screenshots.map((shot, index) => <button
              key={shot}
              type="button"
              aria-current={index === shotSlide ? "true" : undefined}
              aria-label={t("store.coverSlide", { index: index + 1, count: entry.screenshots.length })}
              onClick={() => goToShot(index)}
            ><span className="store-carousel-dot" /></button>)}
          </div>
          <div className="store-carousel-arrows">
            <button type="button" aria-label={t("store.previousImage")} disabled={shotSlide === 0} onClick={() => goToShot(shotSlide - 1)}><ArrowLeftIcon /></button>
            <button type="button" aria-label={t("store.nextImage")} disabled={shotSlide === entry.screenshots.length - 1} onClick={() => goToShot(shotSlide + 1)}><ArrowIcon /></button>
          </div>
        </div> : null}
      </> : null}
      {shotIndex !== null ? <StoreLightbox images={entry.screenshots.map((shot, index) => ({ src: storeImageUrl(shot), alt: t("store.screenshotAlt", { title: entry.title, index: index + 1 }) }))} index={shotIndex} onIndexChange={setShotIndex} onClose={closeShot} title={entry.title} returnFocus={shotOpener.current} /> : null}

      <div className="store-app-body">
        <div className="store-app-body__main">
          <section className="store-app-section" id={`${versionId}-about`}>
            <span className="store-kicker">{t("store.about")}</span>
            <h2>{t("store.about")} {entry.title}</h2>
            {entry.description
              ? <MarkdownDocument source={entry.description} className="store-markdown" />
              : <p>{entry.summary || t("store.noDescription")}</p>}
          </section>

          <section className="store-app-section">
            <span className="store-kicker">{t("store.permissions")}</span>
            <h2>{t("store.permissions")}</h2>
            <p>{t("store.permissionsHelp")}</p>
            {entry.permissions.length
              ? <div className="store-permission-list">{entry.permissions.map((permission) => <StorePermissionCard key={permission} id={permission} runtime={entry.runtime} />)}</div>
              : <p>{t("store.nothingRequested")}</p>}
          </section>
        </div>

        <aside className="store-app-body__aside">
          {maintainedLines.length > 1 ? <section className="store-app-section store-release-lines">
            <h2>{t("store.releaseLines")}</h2>
            <p>{t("store.releaseLinesHelp")}</p>
            <ul className="store-release-lines__list">
              {maintainedLines.map((line) => <li className="store-release-line" key={`${line.id}:${line.channel}`}>
                <div className="store-version-list__head">
                  <strong>{line.label}</strong>
                  {line.channel !== "stable" ? <span className="store-tag">{line.channel}</span> : null}
                  {line.status === "lts" ? <span className="store-tag">{t("store.lts")}</span> : null}
                  {line.recommended ? <span className="store-tag">{t("store.versionCurrent")}</span> : null}
                  {line.security ? <span className="store-tag store-tag--security">{t("store.securityPatch")}</span> : null}
                </div>
                <p>v{line.version}
                  {line.publishedAt ? <> · <time dateTime={line.publishedAt}>{releaseDate.format(new Date(line.publishedAt))}</time></> : null}
                  {line.until ? <> · {t("store.maintainedUntil", { date: releaseDate.format(new Date(line.until)) })}</> : null}
                </p>
                <Button variant="secondary" size="sm" disabled={!line.packageUrl || busy} onClick={() => onInstall(entry, lineRelease(line))}>{t("store.versionInstall", { version: line.version })}</Button>
              </li>)}
            </ul>
          </section> : null}
          <section className="store-app-section store-version-card" id={`${versionId}-versions`}>
            <h2>{t("store.versionHistory")}</h2>
            <p>{t("store.versionHistoryHelp")}</p>
            <ol className="store-version-list">{entry.versionHistory.slice(0, 1).map(versionRow)}</ol>
            {entry.versionHistory.length > 1 ? <Button variant="secondary" size="sm" className="store-version-list__more" onClick={() => setVersionsOpen(true)}>{t("store.versionShowAll", { count: entry.versionHistory.length })}</Button> : null}
            <RumahlModal open={versionsOpen} onClose={() => setVersionsOpen(false)} title={t("store.versionHistory")} description={t("store.versionHistoryHelp")} application={t("store.title")} closeLabel={t("store.close")} className="store-version-modal"
              actions={<Button variant="secondary" onClick={() => setVersionsOpen(false)}>{t("store.close")}</Button>}>
              <div className="store-version-filters">
                <label className="store-version-filter">
                  <span>{t("store.versionSearch")}</span>
                  <input type="search" value={versionQuery} onChange={(event) => setVersionQuery(event.target.value)} placeholder={t("store.versionSearchPlaceholder")} />
                </label>
                <label className="store-version-filter">
                  <span>{t("store.versionLine")}</span>
                  <select value={versionLine} onChange={(event) => setVersionLine(event.target.value)}>
                    <option value="all">{t("store.versionAllLines", { count: entry.versionHistory.length })}</option>
                    {versionLineOptions.map((line) => <option key={line.id} value={line.id}>{line.label} ({line.count})</option>)}
                  </select>
                </label>
                <label className="store-version-filter">
                  <span>{t("store.versionShow")}</span>
                  <select value={versionKind} onChange={(event) => setVersionKind(event.target.value as typeof versionKind)}>
                    <option value="all">{t("store.versionAll")}</option>
                    <option value="security">{t("store.versionSecurity")}</option>
                    <option value="current">{t("store.versionCurrentOnly")}</option>
                  </select>
                </label>
              </div>
              {filteredVersions.length
                ? <ol className="store-version-list store-version-list--modal">{filteredVersions.map(versionRow)}</ol>
                : <p className="store-version-empty">{t("store.versionNoMatches")}</p>}
            </RumahlModal>
          </section>

          <section className="store-app-details">
            <span className="store-kicker">{t("store.appDetails")}</span>
            <dl>
              <div><dt>{t("store.lifecycle")}</dt><dd>{lifecycleLabel}</dd></div>
              <div><dt>{t("store.sourceCode")}</dt><dd>{entry.sourceUrl
                ? <a href={entry.sourceUrl} target="_blank" rel="noreferrer">{t("store.openProject")} ↗</a>
                : "—"}</dd></div>
              <div><dt>{t("store.package")}</dt><dd><a href={entry.packageUrl} target="_blank" rel="noreferrer">{t("store.openPackage")} ↗</a></dd></div>
              <div><dt>{t("store.labelAppId")}</dt><dd><code>{entry.id}</code></dd></div>
            </dl>
          </section>

          <div className="store-trust"><ShieldIcon aria-hidden="true" /><div><strong>{t("store.trustedPackages")}</strong><p>{t("store.trustedPackagesHelp")}</p></div></div>
        </aside>
      </div>

      {related.length ? <section className="store-related">
        <StoreSectionHead kicker={t("store.more")} title={t("store.relatedApps")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allApps")}</Button>} />
        <div className="store-app-list-grid">{related.map((item) => <StoreAppListCard key={entryKey(item)} entry={item} app={undefined} onDetails={onDetails} onOpen={onOpen} />)}</div>
      </section> : null}
    </article>
  </div>;
}

function StoreAppListCard({ entry, app, onDetails, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  onDetails: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t } = useI18n();
  const tone = categoryTone(entry.categories[0]);
  return <button type="button" className="store-app-list-card" data-app-accent data-tone={tone} onClick={() => app ? onOpen(app) : onDetails(entry)}>
    <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
    <span className="store-app-list-card__body">
      <span className="store-app-list-card__title">
        <strong>{entry.title}</strong>
        {app ? <span className="store-pill">{t("store.installedShort")}</span> : null}
      </span>
      <span className="store-app-list-card__summary">{entry.summary || t("store.noDescription")}</span>
    </span>
    <span className="store-app-list-card__action" aria-hidden="true">{app ? t("store.open") : t("store.view")}</span>
  </button>;
}

function StorePromoCard({ entry, onDetails, showCategory = true }: {
  entry: StoreAppEntry;
  onDetails: (entry: StoreAppEntry) => void;
  showCategory?: boolean;
}) {
  const shot = entry.screenshots[0];
  const artwork = shot ? storeImageUrl(shot) : entry.iconUrl ? storeImageUrl(entry.iconUrl) : undefined;
  return <button
    type="button"
    className="store-promo-card"
    data-app-accent
    data-tone={categoryTone(entry.categories[0])}
    data-preview={shot ? "true" : "false"}
    onClick={() => onDetails(entry)}
    aria-label={entry.title}
  >
    {artwork ? <img className="store-promo-card__wash" src={artwork} alt="" loading="lazy" draggable={false} /> : null}
    {shot ? <span className="store-promo-card__media"><img src={storeImageUrl(shot)} alt="" loading="lazy" draggable={false} /></span> : null}
    <span className="store-promo-card__copy">
      <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large />
      {showCategory ? <span className="store-promo-card__category">{entry.categories[0] ?? entry.sourceName}</span> : null}
      <span className="store-promo-card__title">{entry.title}</span>
      <span className="store-promo-card__summary">{entry.summary || entry.categories.join(" · ") || entry.sourceName}</span>
    </span>
    <span className="store-promo-card__arrow" aria-hidden="true"><ArrowIcon /></span>
  </button>;
}

function StoreCollectionCard({ title, summary, apps, index, onSelect }: {
  title: string;
  summary: string;
  apps: readonly StoreAppEntry[];
  index: number;
  onSelect: () => void;
}) {
  const lead = apps[index % Math.max(apps.length, 1)] ?? apps[0];
  return <button
    type="button"
    className="store-collection"
    data-tone={categoryTone(lead?.categories[0])}
    onClick={onSelect}
  >
    <span className="store-collection__top">
      <span className="store-collection__icons" aria-hidden="true">
        {apps.slice(0, 4).map((entry) => <AppArtwork key={entryKey(entry)} id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />)}
      </span>
      <span className="store-collection__arrow" aria-hidden="true"><ArrowIcon /></span>
    </span>
    <span className="store-collection__body">
      <strong>{title}</strong>
      <span>{summary}</span>
    </span>
  </button>;
}

function StoreThemeCard({ theme }: { theme: StoreThemeEntry }) {
  const { t } = useI18n();
  return <article className="store-theme-card">
    <span className="store-theme-card__preview">
      {theme.iconUrl ? <img src={storeImageUrl(theme.iconUrl)} alt="" loading="lazy" /> : <span aria-hidden="true">Aa</span>}
    </span>
    <span className="store-theme-card__body">
      <strong>{theme.title}</strong>
      <span>{theme.summary || t("store.noDescription")}</span>
      <small>{theme.modes.join(" · ") || t("store.themeModes")}</small>
    </span>
  </article>;
}

function StoreDiscoverHome({ entries, featured, popular, recent, categories, collections, themes, feature, featureApps, demo, installed, onDetails, onOpen, onCategory, onBrowseAll, onCollections, onManageThemes, onFeatureTarget }: {
  entries: readonly StoreAppEntry[];
  featured: readonly StoreAppEntry[];
  popular: readonly StoreAppEntry[];
  recent: readonly StoreAppEntry[];
  categories: readonly string[];
  collections: readonly StoreEditorialCollection[];
  themes: readonly StoreThemeEntry[];
  feature: StoreEditorialFeature | null;
  featureApps: readonly StoreAppEntry[];
  demo: boolean;
  installed: (entry: StoreAppEntry) => InstalledApp | undefined;
  onDetails: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
  onCategory: (category: string) => void;
  onBrowseAll: () => void;
  onCollections: () => void;
  onManageThemes: () => void;
  onFeatureTarget: () => void;
}) {
  const { t } = useI18n();
  const slides = (featured.length ? featured : entries).slice(0, 5);
  const slideKey = slides.map(entryKey).join("|");
  const [slide, setSlide] = useState(0);
  useEffect(() => setSlide(0), [slideKey]);
  const index = Math.min(slide, Math.max(slides.length - 1, 0));
  const current = slides[index];
  const move = (next: number) => { if (slides.length > 1) setSlide((next + slides.length) % slides.length); };
  const pending = entries.filter((entry) => !installed(entry));
  const ready = (pending.length ? pending : entries).slice(0, 6);
  const rail = entries.filter((entry) => entry.screenshots.length > 0).slice(0, 8);
  const cards = collections.length
    ? collections
    : categories.slice(0, 3).map((category) => ({ id: category, title: category, summary: t("store.exploreCategory"), category, image: null }));
  const appsFor = (category: string) => category && category !== "All Apps" && category !== "All"
    ? entries.filter((entry) => entry.categories.includes(category))
    : entries;

  const stageArt = current?.screenshots[0] ? storeImageUrl(current.screenshots[0]) : current?.iconUrl ? storeImageUrl(current.iconUrl) : null;

  return <div className="store-web">
    <div className="store-discover-stage" data-tone={categoryTone(current?.categories[0])}>
      {stageArt ? <div className="store-stage-wash" aria-hidden="true"><img key={stageArt} src={stageArt} alt="" /></div> : null}
      <header className="store-discover-head">
        <h1>{t("store.discover")}<span>.</span></h1>
        <p>{t("store.discoverSubtitle")}</p>
        {demo ? <p className="store-demo-note">{t("store.demoNotice")}</p> : null}
        <nav className="store-category-strip" aria-label={t("store.categories")}>
          <button type="button" className="store-category-chip" onClick={onBrowseAll}><CategoryGlyph category="All apps" /> {t("store.allApps")}</button>
          {categories.map((category) => <button
            key={category}
            type="button"
            className="store-category-chip"
            data-tone={categoryTone(category)}
            onClick={() => onCategory(category)}
          ><CategoryGlyph category={category} /> {category}</button>)}
        </nav>
      </header>

      {current ? <section className="store-section store-spotlight-section" aria-roledescription="carousel" aria-label={t("store.spotlight")}>
        <StoreSectionHead title={t("store.spotlight")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.browseFeatured")}</Button>} />
        <div className="store-carousel-viewport">
          <div className="store-spotlight-group" data-count="1">
            <StorePromoCard entry={current} onDetails={onDetails} />
          </div>
        </div>
        {slides.length > 1 ? <div className="store-carousel-controls">
          <div className="store-carousel-dots" aria-label={t("store.spotlight")}>
            {slides.map((entry, dotIndex) => <button
              key={entryKey(entry)}
              type="button"
              aria-current={dotIndex === index ? "true" : undefined}
              aria-label={t("store.coverSlide", { index: dotIndex + 1, count: slides.length })}
              onClick={() => setSlide(dotIndex)}
            ><span className="store-carousel-dot" /></button>)}
          </div>
          <div className="store-carousel-arrows">
            <button type="button" aria-label={t("store.previousFeatured")} disabled={index === 0} onClick={() => move(index - 1)}><ArrowLeftIcon /></button>
            <button type="button" aria-label={t("store.nextFeatured")} disabled={index === slides.length - 1} onClick={() => move(index + 1)}><ArrowIcon /></button>
          </div>
        </div> : null}
      </section> : null}
    </div>

    {ready.length ? <section className="store-section">
      <StoreSectionHead title={t("store.readyToInstall")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allInstallable")}</Button>} />
      <div className="store-app-list-grid">
        {ready.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} onOpen={onOpen} />)}
      </div>
    </section> : null}

    {rail.length ? <section className="store-section">
      <StoreSectionHead title={t("store.exploreMore")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allApps")}</Button>} />
      <div className="store-promo-rail">
        <div className="store-promo-rail__track">
          {rail.map((entry) => <div className="store-promo-rail__slide" key={entryKey(entry)}><StorePromoCard entry={entry} onDetails={onDetails} showCategory={false} /></div>)}
        </div>
      </div>
    </section> : null}

    {cards.length ? <section className="store-section">
      <StoreSectionHead title={t("store.collections")} action={<Button variant="ghost" size="sm" onClick={onCollections} rightIcon={<ArrowIcon />}>{t("store.allCollections")}</Button>} />
      <div className="store-collections">
        {cards.map((card, cardIndex) => <StoreCollectionCard
          key={card.id}
          title={card.title}
          summary={card.summary}
          apps={appsFor(card.category)}
          index={cardIndex}
          onSelect={() => card.category ? onCategory(card.category) : onBrowseAll()}
        />)}
      </div>
    </section> : null}

    {(popular.length || recent.length) ? <div className="store-columns">
      {popular.length ? <section>
        <StoreSectionHead title={t("store.popularPicks")} />
        <div className="store-app-list-grid">{popular.slice(0, 4).map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} onOpen={onOpen} />)}</div>
      </section> : null}
      {recent.length ? <section>
        <StoreSectionHead title={t("store.newArrivals")} />
        <div className="store-app-list-grid">{recent.slice(0, 4).map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} onOpen={onOpen} />)}</div>
      </section> : null}
    </div> : null}

    {themes.length ? <section className="store-section">
      <StoreSectionHead title={t("store.themesForShell")} action={<Button variant="ghost" size="sm" onClick={onManageThemes} rightIcon={<ArrowIcon />}>{t("store.manageThemes")}</Button>} />
      <div className="store-theme-row">
        {themes.slice(0, 3).map((theme) => <StoreThemeCard key={`${theme.sourceId}:${theme.id}`} theme={theme} />)}
      </div>
    </section> : null}

    {feature ? <section className="store-feature-band">
      <div className="store-feature-band__copy">
        <p className="store-kicker">{feature.eyebrow}</p>
        <h2>{feature.title}</h2>
        <p>{feature.summary}</p>
        <Button variant="primary" onClick={onFeatureTarget}>{feature.cta}</Button>
      </div>
      {featureApps[0]?.screenshots[0] ? <div className="store-feature-band__media"><img src={storeImageUrl(featureApps[0].screenshots[0])} alt="" loading="lazy" /></div> : null}
    </section> : null}
  </div>;
}

export function scrollToTop(element: HTMLElement | null | undefined, top = 0): void {
  if (!element) return;
  if (typeof element.scrollTo === "function") element.scrollTo({ top });
  else element.scrollTop = top;
}

export function StoreApp() {
  const { t, locale } = useI18n();
  const { live, open, state, mode } = useShell();
  const { tuning } = useThemeTuning();
  const windowLocation = useWindowLocation();
  const topbarHost = useAppTopbarHost();
  const sources = useStoreSources();
  const catalog = useAppCatalog();
  const installFeature = useFeature("app.install");
  const [states, setStates] = useState<Record<string, SourceState>>({});
  const [sourceFilter, setSourceFilter] = useState<string>("all");
  const [categoryFilter, setCategoryFilter] = useState<string | null>(null);
  const [view, setView] = useState<StoreView>("discover");
  const [query, setQuery] = useState("");
  const [catalogSort, setCatalogSort] = useState<"az" | "featured">("az");
  const [catalogAvailability, setCatalogAvailability] = useState<"all" | "installable">("all");
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const [reload, setReload] = useState(0);
  const [installing, setInstalling] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [focusVersion, setFocusVersion] = useState<string | null>(null);
  const [developerKey, setDeveloperKey] = useState<string | null>(null);
  const [developerOriginKey, setDeveloperOriginKey] = useState<string | null>(null);
  const [certificate, setCertificate] = useState<{ host: string; fingerprint: string; sourceName: string } | null>(null);
  const [trusting, setTrusting] = useState(false);
  const [trustError, setTrustError] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const searchFieldRef = useRef<HTMLDivElement>(null);
  const returnScroll = useRef<number | null>(null);
  const launchHandled = useRef<string>("");
  const fullscreen = windowLocation !== null && state.windows.some((window) => window.location === windowLocation && window.fullscreen === true);
  const launchRequest = useMemo(() => {
    if (!windowLocation) return null;
    const query = windowLocation.split("?")[1]?.split("#")[0] ?? "";
    const params = new URLSearchParams(query);
    const appId = params.get("app") ?? "";
    if (!APP_ID.test(appId)) return null;
    const version = params.get("version")?.slice(0, 128) ?? "";
    return { appId, version };
  }, [windowLocation]);

  useEffect(() => {
    if (!live) {
      setStates({});
      return;
    }
    const controller = new AbortController();
    const enabled = sources.sources.filter((source) => source.enabled);
    setStates((previous) => Object.fromEntries(enabled.map((source) => [source.id, previous[source.id] ?? { status: "loading", apps: [], themes: [], editorial: null }])));
    let alive = true;
    void Promise.all(enabled.map(async (source) => {
      try {
        const index = await fetchStoreIndex(live.request, source, controller.signal);
        if (alive) setStates((previous) => ({ ...previous, [source.id]: { status: "ready", apps: index.apps, themes: index.themes, editorial: index.editorial } }));
      } catch (failure) {
        if (alive) {
          if (failure instanceof UntrustedCertificateError) {
            setCertificate((current) => current ?? { host: failure.host, fingerprint: failure.fingerprint, sourceName: source.name });
          }
          setStates((previous) => ({ ...previous, [source.id]: { status: "error", apps: [], themes: [], editorial: null } }));
        }
      }
    }));
    return () => { alive = false; controller.abort(); };
  }, [live, sources.sources, reload]);

  useEffect(() => {
    if (sourceFilter !== "all" && !sources.sources.some((source) => source.id === sourceFilter && source.enabled)) {
      setSourceFilter("all");
      setSelectedKey(null);
      setDeveloperKey(null);
      setDeveloperOriginKey(null);
    }
  }, [sourceFilter, sources.sources]);

  const scrollSurface = () => contentRef.current;
  useEffect(() => {
    if (!searchFocusTick) return;
    requestAnimationFrame(() => {
      const input = searchFieldRef.current?.querySelector("input");
      if (input && input.offsetParent !== null) input.focus();
    });
  }, [searchFocusTick]);
  const resetDeveloper = () => {
    setDeveloperKey(null);
    setDeveloperOriginKey(null);
  };
  const openDetails = (entry: StoreAppEntry, version: string | null = null) => {
    if (!selectedKey) returnScroll.current = scrollSurface()?.scrollTop ?? 0;
    setSelectedKey(entryKey(entry));
    setFocusVersion(version);
    scrollToTop(scrollSurface());
  };
  const openDeveloper = (entry: StoreAppEntry) => {
    const key = publisherKey(entry);
    if (!key) return;
    setDeveloperOriginKey(selectedKey);
    setSelectedKey(null);
    setDeveloperKey(key);
    scrollToTop(scrollSurface());
  };
  const closeDeveloper = () => {
    const origin = developerOriginKey;
    setDeveloperKey(null);
    setDeveloperOriginKey(null);
    setSelectedKey(origin);
    scrollToTop(scrollSurface());
  };
  const closeDetails = () => {
    returnScroll.current = returnScroll.current ?? 0;
    setSelectedKey(null);
    setFocusVersion(null);
  };
  useEffect(() => {
    if (selectedKey) return;
    const scroller = scrollSurface();
    if (returnScroll.current !== null) {
      const top = returnScroll.current;
      returnScroll.current = null;
      requestAnimationFrame(() => scrollToTop(scroller, top));
      return;
    }
    scrollToTop(scroller);
  }, [view, sourceFilter, categoryFilter, query, selectedKey]);

  useEffect(() => {
    if (!selectedKey) return;
    const close = (event: KeyboardEvent) => { if (event.key === "Escape" && !document.querySelector("dialog[open], .store-lightbox")) { returnScroll.current = returnScroll.current ?? 0; setSelectedKey(null); } };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [selectedKey]);

  const enabledSources = useMemo(() => sources.sources.filter((source) => source.enabled), [sources.sources]);
  const allEntries = useMemo(() => enabledSources.flatMap((source) => states[source.id]?.apps ?? []), [enabledSources, states]);
  const loading = Boolean(live) && enabledSources.some((source) => !states[source.id] || states[source.id]?.status === "loading");
  const failing = enabledSources.filter((source) => states[source.id]?.status === "error");
  const installed = (entry: StoreAppEntry) => catalog.apps.find((app) => app.id === entry.id);

  useEffect(() => {
    if (!launchRequest || loading || selectedKey) return;
    const key = windowLocation ?? "";
    if (launchHandled.current === key) return;
    const entry = allEntries.find((item) => item.id === launchRequest.appId);
    if (!entry) return;
    launchHandled.current = key;
    openDetails(entry, launchRequest.version || null);
  }, [launchRequest, allEntries, loading, selectedKey, windowLocation]);
  const selected = selectedKey ? allEntries.find((entry) => entryKey(entry) === selectedKey) ?? null : null;
  const selectedApp = selected ? installed(selected) : undefined;
  const selectedSource = selected ? enabledSources.find((source) => source.id === selected.sourceId) : undefined;
  const developerEntries = useMemo(() => developerKey ? allEntries.filter((entry) => publisherKey(entry) === developerKey) : [], [allEntries, developerKey]);
  const developer = developerKey && developerEntries.length ? { name: publisherLabel(developerEntries[0]!), entries: developerEntries } : null;
  const developerOrigin = developerOriginKey ? allEntries.find((entry) => entryKey(entry) === developerOriginKey) ?? null : null;
  const developerBackLabel = developerOrigin?.title ?? t("store.allApps");
  const home = !selected && !developer && view === "discover" && sourceFilter === "all" && !query.trim() && categoryFilter === null;

  useEffect(() => {
    if (selectedKey && !loading && !selected) setSelectedKey(null);
  }, [loading, selected, selectedKey]);

  const prioritizedEntries = useMemo(() => [...allEntries].sort((left, right) =>
    Number(right.featured) - Number(left.featured) ||
    (right.downloads ?? -1) - (left.downloads ?? -1) ||
    (right.rating ?? 0) - (left.rating ?? 0) ||
    left.title.localeCompare(right.title)), [allEntries]);
  const allCategories = useMemo(() => Array.from(new Set(allEntries.flatMap((entry) => entry.categories))).sort((left, right) => left.localeCompare(right)), [allEntries]);
  const allThemes = useMemo(() => enabledSources.flatMap((source) => states[source.id]?.themes ?? []), [enabledSources, states]);
  const editorial = useMemo(() => {
    const ordered = [...enabledSources].sort((left, right) => Number(storeSourceKind(right) === "official") - Number(storeSourceKind(left) === "official"));
    for (const source of ordered) {
      const value = states[source.id]?.editorial;
      if (value) return value;
    }
    return null;
  }, [enabledSources, states]);
  const editorialApps = (ids: readonly string[]) => ids
    .map((id) => allEntries.find((entry) => entry.id === id))
    .filter((entry): entry is StoreAppEntry => Boolean(entry));
  const featuredEntries = editorial?.featured.length ? editorialApps(editorial.featured) : prioritizedEntries.filter((entry) => entry.featured);
  const popularEntries = editorial?.popular.length
    ? editorialApps(editorial.popular)
    : [...allEntries].sort((left, right) => (right.downloads ?? 0) - (left.downloads ?? 0)).slice(0, 4);
  const recentEntries = editorial?.recent.length ? editorialApps(editorial.recent) : [];
  const featureApps = editorial?.feature ? editorialApps(editorial.feature.appIds) : [];
  const categoryEntries = useMemo(() => {
    const grouped = new Map<string, StoreAppEntry[]>();
    for (const entry of allEntries) for (const category of entry.categories) {
      const apps = grouped.get(category) ?? [];
      apps.push(entry);
      grouped.set(category, apps);
    }
    return Array.from(grouped, ([category, apps]) => {
      const lead = apps.find((entry) => entry.screenshots.length > 0) ?? apps[0];
      return { category, apps, lead };
    }).sort((left, right) => right.apps.length - left.apps.length || left.category.localeCompare(right.category));
  }, [allEntries]);
  const sourceEntries = useMemo(() => sourceFilter === "all" ? allEntries : allEntries.filter((entry) => entry.sourceId === sourceFilter), [allEntries, sourceFilter]);
  const entries = useMemo(() => {
    const trimmed = query.trim();
    const matched = trimmed
      ? new Set(searchStoreApps(sourceEntries, trimmed).map((entry) => entryKey(entry)))
      : null;
    return sourceEntries
      .filter((entry) => !matched || matched.has(entryKey(entry)))
      .filter((entry) => categoryFilter === null || entry.categories.includes(categoryFilter))
      .sort((left, right) => left.title.localeCompare(right.title));
  }, [sourceEntries, categoryFilter, query]);
  const catalogEntries = useMemo(() => entries
    .filter((entry) => catalogAvailability === "all" || !catalog.apps.some((app) => app.id === entry.id))
    .sort((left, right) => catalogSort === "featured"
      ? Number(right.featured) - Number(left.featured) || left.title.localeCompare(right.title)
      : left.title.localeCompare(right.title)), [entries, catalogAvailability, catalogSort, catalog.apps]);
  const catalogGroups = useMemo(() => {
    if (categoryFilter) return [{ name: categoryFilter, entries: catalogEntries }];
    const grouped = new Map<string, StoreAppEntry[]>();
    for (const entry of catalogEntries) {
      for (const category of entry.categories.length ? entry.categories : [""]) {
        const list = grouped.get(category) ?? [];
        list.push(entry);
        grouped.set(category, list);
      }
    }
    return Array.from(grouped, ([name, entries]) => ({ name, entries })).sort((left, right) => left.name.localeCompare(right.name));
  }, [catalogEntries, categoryFilter]);
  const moreFromSource = useMemo(() => selected ? allEntries.filter((entry) => entry.sourceId === selected.sourceId && entryKey(entry) !== selectedKey) : [], [allEntries, selected, selectedKey]);
  const libraryEntries = useMemo(() => catalog.apps.map((app) => ({ app, entry: allEntries.find((entry) => entry.id === app.id) })).filter(({ app, entry }) => !query.trim() || `${app.title} ${app.id} ${entry?.publisher ?? ""}`.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())), [allEntries, catalog.apps, query]);
  const today = new Intl.DateTimeFormat(locale, { weekday: "long", month: "long", day: "numeric" }).format(new Date());
  const filteredSource = sourceFilter === "all" ? undefined : enabledSources.find((source) => source.id === sourceFilter);
  const filteredSourceKind = filteredSource ? storeSourceKind(filteredSource) : null;
  const sourceName = sourceFilter === "all" ? t("store.allSources") : filteredSource?.name ?? t("store.sources");
  const selectedSourceHost = selectedSource ? new URL(selectedSource.url).hostname : null;

  const discover = () => {
    setView("discover");
    setSourceFilter("all");
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const showOverview = (next: "categories" | "sources") => {
    setView(next);
    setSourceFilter("all");
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const browseAll = () => {
    setView("all");
    setSourceFilter("all");
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const openSearch = () => {
    setView("search");
    setSourceFilter("all");
    setCategoryFilter(null);
    setSelectedKey(null);
    resetDeveloper();
    setSearchFocusTick((value) => value + 1);
  };
  const mobileIslandItems: MobileIslandNavItem[] = [
    { id: "discover", label: t("store.discover"), icon: <SparkIcon aria-hidden="true" /> },
    { id: "all", label: t("store.allApps"), icon: <GridIcon aria-hidden="true" /> },
    { id: "library", label: t("store.myApps"), icon: <WindowStackIcon aria-hidden="true" /> },
    { id: "search", label: t("store.searchTab"), icon: <SearchIcon aria-hidden="true" /> }
  ];
  const navigateFromIsland = (id: string) => {
    if (id === "discover") discover();
    else if (id === "all") browseAll();
    else if (id === "categories") showOverview("categories");
    else if (id === "library") showLibrary();
    else if (id === "sources") showOverview("sources");
    else if (id === "search") openSearch();
  };
  const showLibrary = () => {
    setView("library");
    setSourceFilter("all");
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const selectSource = (id: string) => {
    setView("all");
    setSourceFilter(id);
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const addOfficialStore = () => {
    setError(null);
    try {
      sources.add(t("storeSources.officialName"), OFFICIAL_STORE_INDEX_URL);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : t("storeSources.invalid"));
    }
  };
  const runFeatureTarget = () => {
    const target = editorial?.feature?.target?.trim() ?? "";
    if (target && target !== "all" && target !== "All" && target !== "All Apps" && target !== "featured" && allCategories.includes(target)) selectCategory(target);
    else browseAll();
  };
  const selectCategory = (category: string) => {
    setView("all");
    setCategoryFilter(category);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const clearCategory = () => {
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
  };
  const updateQuery = (value: string) => {
    setQuery(value);
    setSelectedKey(null);
    resetDeveloper();
    if (view !== "library" && view !== "search") setView("search");
  };

  const openInstalled = (app: InstalledApp) => {
    open(appPath(app.id));
  };

  const install = async (entry: StoreAppEntry, release?: StoreAppRelease) => {
    if (!live || installing || installFeature.state !== "ready") return;
    if (live.demo) {
      setError(t("store.demoOnly"));
      return;
    }
    if (release && !release.packageUrl) {
      setError(t("store.versionUnavailable"));
      return;
    }
    const target = release
      ? { ...entry, version: release.version, packageUrl: release.packageUrl! }
      : entry;
    const updating = Boolean(catalog.apps.find((app) => app.id === entry.id));
    setInstalling(entryKey(entry));
    setError(null);
    const controller = new AbortController();
    try {
      const files = await fetchStorePackage(live.request, target, controller.signal);
      await importPackage(live.request, files, browserProfile().id, controller.signal, "store");
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      showToast({ title: entry.title, message: updating ? t("store.updated") : t("store.installed"), variant: "success" });
    } catch (failure) {
      if (failure instanceof UntrustedCertificateError) {
        setCertificate({ host: failure.host, fingerprint: failure.fingerprint, sourceName: entry.sourceName });
      } else {
        const existing = catalog.apps.find((app) => app.id === entry.id);
        setError(release && existing && release.version !== existing.version
          ? t("store.versionInstallFailed", { title: entry.title, version: release.version })
          : updating
            ? t("store.updateFailed", { title: entry.title })
            : t("store.installFailed", { title: entry.title }));
      }
    } finally {
      setInstalling(null);
    }
  };

  const confirmCertificate = async () => {
    if (!live || !certificate || trusting) return;
    setTrusting(true);
    setTrustError(false);
    const controller = new AbortController();
    try {
      await trustStoreCertificate(live.request, certificate.host, certificate.fingerprint, controller.signal);
      setCertificate(null);
      setReload((value) => value + 1);
    } catch {
      setTrustError(true);
    } finally {
      setTrusting(false);
    }
  };

  const searching = view === "search";
  const returnLabel = searching ? query.trim() ? t("store.results") : t("store.search") : query.trim() ? t("store.results") : view === "library" ? t("store.myApps") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const detailBackLabel = developer ? developer.name : returnLabel;
  const headerKicker = searching ? query.trim() ? t("store.results") : t("store.searchTab") : view === "categories" ? t("store.browse") : view === "sources" ? t("store.catalog") : selected ? t("store.catalog") : query.trim() ? t("store.results") : view === "library" ? t("store.library") : sourceFilter !== "all" ? t("store.source") : categoryFilter ? t("store.category") : view === "all" ? t("store.catalog") : t("store.today");
  const headerTitle = searching ? query.trim() ? t("store.resultsFor", { query: query.trim() }) : t("store.search") : view === "categories" ? t("store.categories") : view === "sources" ? t("store.sources") : selected ? selected.sourceName : query.trim() ? t("store.resultsFor", { query: query.trim() }) : view === "library" ? t("store.myApps") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const headerHelp = searching ? query.trim() ? t("store.appCount", { count: entries.length }) : t("store.searchHelp") : view === "categories" ? t("store.categoriesHelp") : view === "sources" ? t("store.sourcesHelp") : selected ? selectedSourceHost ?? selected.sourceName : query.trim() ? t("store.appCount", { count: entries.length }) : view === "library" ? t("store.libraryHelp") : sourceFilter !== "all" ? t("store.appCount", { count: sourceEntries.length }) : categoryFilter ? t("store.appCount", { count: entries.length }) : view === "all" ? t("store.allAppsHelp") : t("store.headlineHelp");
  const headerAside = searching ? loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : query.trim() ? "" : t("store.appCount", { count: allEntries.length }) : view === "sources" || view === "categories" ? "" : loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : view === "library" ? t("store.appCount", { count: libraryEntries.length }) : query.trim() || sourceFilter !== "all" || categoryFilter ? "" : view === "all" ? t("store.appCount", { count: entries.length }) : today;

  const searchLabel = view === "library" ? t("store.searchInstalled") : sourceFilter !== "all" ? t("store.searchInSource", { source: sourceName }) : t("store.search");
  const topbar = <div className="store-topbar">
    <span className="store-topbar__nav-surface" aria-hidden="true" />
    <div className="store-topbar__brand">
      <span className="store-topbar__mark" aria-hidden="true"><StoreIcon /></span>
      <strong>{t("store.title")}</strong>
    </div>
    <div className="store-topbar__search">
      <RumahlInputGroup prefix={<SearchIcon aria-hidden="true" />} type="search" value={query} onChange={(event) => updateQuery(event.target.value)} placeholder={searchLabel} aria-label={searchLabel}
        suffix={query ? <IconButton label={t("store.clearSearch")} size="xs" variant="ghost" onClick={() => updateQuery("")}>×</IconButton> : undefined} />
    </div>
    <IconButton label={t("store.refresh")} title={t("store.refresh")} size="sm" variant="ghost" loading={loading} onClick={() => setReload((value) => value + 1)}><RefreshIcon /></IconButton>
  </div>;

  return <>
    {topbarHost ? createPortal(topbar, topbarHost) : null}
    <main className="store-app" data-background-motion={tuning.wallpaperMotion === false ? "false" : "true"}>
      {mode === "mobile" ? <MobileNavBar
        title={t("store.title")}
        back={selected || developer
          ? <button type="button" className="mobile-nav-bar__back" onClick={selected ? closeDetails : closeDeveloper}>
              <ArrowLeftIcon aria-hidden="true" /><span>{selected ? returnLabel : developerBackLabel}</span>
            </button>
          : undefined}
        actions={<IconButton label={t("store.refresh")} title={t("store.refresh")} size="sm" variant="ghost" loading={loading} onClick={() => setReload((value) => value + 1)}><RefreshIcon /></IconButton>}
      /> : null}
      {fullscreen || !topbarHost ? <div className="store-inline-tools">
        <div className="store-inline-tools__search"><RumahlInputGroup prefix={<SearchIcon aria-hidden="true" />} type="search" value={query} onChange={(event) => updateQuery(event.target.value)} placeholder={searchLabel} aria-label={searchLabel} /></div>
        <IconButton label={t("store.refresh")} title={t("store.refresh")} size="sm" variant="ghost" loading={loading} onClick={() => setReload((value) => value + 1)}><RefreshIcon /></IconButton>
      </div> : null}

      <AppNavLayout
        className="store-nav-layout"
        contentClassName="store-content"
        contentRef={contentRef}
        sidebar={
        <aside className="rumahl-sidenav store-sidebar">
          <div className="store-sidebar__inner">
          <SidenavSection>
            <SidenavItem as="button" type="button" aria-current={view === "discover" ? "page" : undefined} onClick={discover} icon={<SparkIcon />}>{t("store.discover")}</SidenavItem>
            <SidenavItem as="button" type="button" aria-current={view === "all" && sourceFilter === "all" ? "page" : undefined} onClick={browseAll} icon={<GridIcon />}>{t("store.allApps")}</SidenavItem>
            <SidenavItem as="button" type="button" current={view === "categories"} onClick={() => showOverview("categories")} icon={<GridIcon />}>{t("store.categories")}</SidenavItem>
          </SidenavSection>
          <SidenavSection title={t("store.onDevice")}>
            <SidenavItem as="button" type="button" aria-current={view === "library" ? "page" : undefined} onClick={showLibrary} icon={<WindowStackIcon />}>{t("store.myApps")}</SidenavItem>
          </SidenavSection>
          <SidenavSection title={t("store.sources")}>
            <SidenavItem as="button" type="button" current={view === "sources"} onClick={() => showOverview("sources")} icon={<StoreIcon />}>{t("store.sourcesOverview")}</SidenavItem>
            {enabledSources.map((source) => {
              const sourceState = states[source.id];
              const count = sourceState?.apps.length ?? 0;
              return <SidenavItem as="button" type="button" key={source.id} className="store-source-item" aria-current={sourceFilter === source.id ? "page" : undefined} onClick={() => selectSource(source.id)}
                icon={<span className="store-status-dot" data-state={sourceState?.status ?? "loading"} />}>
                <span className="store-source-name">{source.name}</span>
                <span className="store-source-count">{sourceState?.status === "error" ? "!" : sourceState?.status === "loading" ? "…" : count}</span>
              </SidenavItem>;
            })}
            <SidenavItem as="button" type="button" onClick={() => open("/settings/store")} icon={<SettingsIcon />}>{t("store.manageSources")}</SidenavItem>
          </SidenavSection>
          </div>
        </aside>
        }
        mobileNav={{
          label: t("store.navigation"),
          items: mobileIslandItems,
          value: view,
          onChange: navigateFromIsland
        }}
      >
          {selected ? <StoreDetail entry={selected} app={selectedApp} source={selectedSource} more={moreFromSource} installing={installing === entryKey(selected)} busy={installing !== null || installFeature.state !== "ready"} initialVersion={focusVersion}
            backLabel={detailBackLabel} onSource={() => selectSource(selected.sourceId)} onBack={closeDetails} onBrowseAll={browseAll} onCategory={selectCategory} onDetails={openDetails} onDeveloper={openDeveloper} onInstall={install} onOpen={openInstalled} /> : developer ? <StoreDeveloper developer={developer.name} entries={developer.entries} backLabel={developerBackLabel} installing={installing} busy={installing !== null || installFeature.state !== "ready"} installed={installed} onBack={closeDeveloper} onDetails={openDetails} onInstall={install} onOpen={openInstalled} /> : <>
            {home || view === "all" ? null : <header className="store-page-head">
              <div>
                <p className="store-kicker">{headerKicker}</p>
                <h1>{headerTitle}</h1>
                <p>{headerHelp}</p>
              </div>
              <div className="store-page-head__aside">
                <span>{headerAside}</span>
              </div>
            </header>}

            {!home && view === "all" && filteredSourceKind === "community" ? <p className="store-community-note"><ShieldIcon aria-hidden="true" />{t("store.communitySourceNotice")}</p> : null}

            {failing.map((source) => <p className="store-source-error" role="status" key={source.id}>{t("store.sourceUnavailable", { name: source.name })}</p>)}
            {error ? <p className="store-source-error" role="alert">{error}</p> : null}
            {installFeature.state !== "ready" && !live?.demo ? <p className="store-source-error" role="status">{t("store.installUnavailable")}</p> : null}
            {view !== "library" && sources.sources.length === 0 ? <section className="store-empty"><StoreIcon aria-hidden="true" /><h2>{t("store.noSources")}</h2><p>{t("store.noSourcesHelp")}</p><Button variant="primary" onClick={addOfficialStore}>{t("storeSources.addOfficial")}</Button><Button onClick={() => open("/settings/store")}>{t("store.addSource")}</Button></section> : null}
            {view !== "library" && loading && allEntries.length === 0 ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div> : null}

            {view === "search" ? <div className="store-search-page">
              <div className="store-search-page__field" ref={searchFieldRef}>
                <RumahlInputGroup prefix={<SearchIcon aria-hidden="true" />} type="search" value={query} onChange={(event) => updateQuery(event.target.value)} placeholder={t("store.search")} aria-label={t("store.search")}
                  suffix={query ? <IconButton label={t("store.clearSearch")} size="xs" variant="ghost" onClick={() => updateQuery("")}>×</IconButton> : undefined} />
              </div>
              {query.trim()
                ? entries.length === 0 && !loading ? <section className="store-empty"><SearchIcon aria-hidden="true" /><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section>
                  : <div className="store-app-list-grid">{entries.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={openDetails} onOpen={openInstalled} />)}</div>
                : <section className="store-search-prompt"><span><SearchIcon aria-hidden="true" /></span><p className="store-kicker">{t("store.searchTab")}</p><h2>{t("store.exploreApps")}</h2><p>{t("store.searchPrompt")}</p></section>}
            </div> : view === "sources" ? <>
              <section className="store-panel"><h2>{t("store.howStoreWorks")}</h2><p>{t("store.sourceWorkflow")}</p></section>
              <div className="store-source-overview">{sources.sources.map((source) => <section className="store-panel" key={source.id}>
                <div className="store-panel__head"><h3>{source.name}</h3><span className="store-panel__tags"><SourceKindTag kind={storeSourceKind(source)} /><span className="store-tag">{!source.enabled ? t("store.sourceDisabled") : states[source.id]?.status === "error" ? t("store.sourceFailed") : states[source.id]?.status === "ready" ? t("store.appCount", { count: states[source.id]?.apps.length ?? 0 }) : <LoadingStatus className="loading-status--inline" label={t("store.loading")} />}</span></span></div>
                <p className="store-source-url">{source.url}</p>
                <div className="store-source-overview__actions"><Button size="sm" disabled={!source.enabled} onClick={() => selectSource(source.id)}>{t("store.browseSource")}</Button><Button variant="ghost" size="sm" onClick={() => open("/settings/store")}>{t("store.manageSources")}</Button></div>
              </section>)}</div>
            </> : view === "categories" ? <section className="store-category-overview">
              {categoryEntries.map((group, index) => <StoreCategoryCard key={group.category} category={group.category} apps={group.apps} lead={group.lead} index={index} onSelect={selectCategory} />)}
            </section> : home ? <StoreDiscoverHome
              entries={prioritizedEntries}
              featured={featuredEntries}
              popular={popularEntries}
              recent={recentEntries}
              categories={allCategories}
              collections={editorial?.collections ?? []}
              themes={allThemes}
              feature={editorial?.feature ?? null}
              featureApps={featureApps}
              demo={Boolean(live?.demo)}
              installed={installed}
              onDetails={openDetails}
              onOpen={openInstalled}
              onCategory={selectCategory}
              onBrowseAll={browseAll}
              onCollections={() => showOverview("categories")}
              onManageThemes={() => open("/settings/display/themes")}
              onFeatureTarget={runFeatureTarget}
            /> : view === "library" ? <>
              {catalog.status === "loading" ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div>
                : libraryEntries.length === 0 ? <section className="store-empty"><StoreIcon aria-hidden="true" /><h2>{query.trim() ? t("store.empty") : t("store.noInstalled")}</h2><p>{query.trim() ? t("store.emptyHelp") : t("store.noInstalledHelp")}</p><Button variant="primary" onClick={browseAll}>{t("store.allApps")}</Button></section>
                : <section className="store-grid store-library-grid">{libraryEntries.map(({ app, entry }) => <article className="store-grid-card store-library-card" key={app.id}>
                  <div className="store-grid-card__main">
                    <span className="store-grid-card__head">
                      <AppArtwork id={app.id} title={app.title} iconUrl={entry?.iconUrl} />
                      <span className="store-grid-card__title"><strong>{app.title}</strong><small>{entry?.sourceName ?? t("store.sourceNotInCatalog")}</small></span>
                    </span>
                    <span className="store-grid-card__summary">{entry?.summary || t("store.installedApp")}</span>
                    <span className="store-grid-card__meta"><span className="store-tag">v{app.version}</span>{entry?.rating !== null && entry?.rating !== undefined ? <span className="store-rating">{ratingLabel(entry.rating)}</span> : null}</span>
                  </div>
                  <div className="store-library-actions">{entry ? <Button variant="ghost" size="sm" onClick={() => openDetails(entry)}>{t("store.details")}</Button> : null}<Button variant="secondary" size="sm" rightIcon={<ArrowIcon />} onClick={() => openInstalled(app)}>{t("store.open")}</Button></div>
                </article>)}</section>}
            </> : <div className="store-catalog">
              <header className="store-catalog-head">
                <h1>{t("store.allApps")}<span>.</span></h1>
                <nav className="store-category-strip" aria-label={t("store.categories")}>
                  <button type="button" className="store-category-chip" aria-current={categoryFilter === null ? "page" : undefined} onClick={clearCategory}><CategoryGlyph category="All apps" /> {t("store.allApps")}</button>
                  {allCategories.map((category) => <button
                    key={category}
                    type="button"
                    className="store-category-chip"
                    data-tone={categoryTone(category)}
                    aria-current={categoryFilter === category ? "page" : undefined}
                    onClick={() => selectCategory(category)}
                  ><CategoryGlyph category={category} /> {category}</button>)}
                </nav>
                {live?.demo ? <p className="store-demo-note">{t("store.demoNotice")}</p> : null}
              </header>
              <div className="store-results-bar">
                <p className="store-result-note">{t("store.listings", { count: catalogEntries.length })}</p>
                <div className="store-results-controls">
                  <div className="store-sort" role="group" aria-label={t("store.availabilityTitle")}>
                    <button type="button" aria-current={catalogAvailability === "all" ? "true" : undefined} onClick={() => setCatalogAvailability("all")}>{t("store.filterAll")}</button>
                    <button type="button" aria-current={catalogAvailability === "installable" ? "true" : undefined} onClick={() => setCatalogAvailability("installable")}>{t("store.filterInstallable")}</button>
                  </div>
                  <div className="store-sort" role="group" aria-label={t("store.sortTitle")}>
                    <button type="button" aria-current={catalogSort === "az" ? "true" : undefined} onClick={() => setCatalogSort("az")}>{t("store.sortAz")}</button>
                    <button type="button" aria-current={catalogSort === "featured" ? "true" : undefined} onClick={() => setCatalogSort("featured")}>{t("store.featured")}</button>
                  </div>
                </div>
              </div>
              {catalogEntries.length === 0 && !loading
                ? <section className="store-empty"><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section>
                : <div className="store-catalog-groups">
                  {catalogGroups.map((group, index) => <section key={group.name} data-wide={group.entries.length > 3} aria-labelledby={`catalog-category-${index}`}>
                    <h2 id={`catalog-category-${index}`}>
                      <button type="button" className="store-catalog-category-title" data-tone={categoryTone(group.name)} onClick={() => group.name ? selectCategory(group.name) : clearCategory()}>
                        <span><CategoryGlyph category={group.name || "All apps"} /></span>{group.name || t("store.appsHeading")}
                      </button>
                    </h2>
                    <div className="store-app-list-grid">{group.entries.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={openDetails} onOpen={openInstalled} />)}</div>
                  </section>)}
                </div>}
            </div>}
            {view !== "library" && sources.sources.length > 0 && !loading && allEntries.length === 0 && failing.length === 0 ? <section className="store-empty"><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section> : null}
          </>}
      </AppNavLayout>

      {certificate ? <RumahlModal open kind="alert" onClose={() => { if (!trusting) setCertificate(null); }} title={t("store.certificate.title")} description={t("store.certificate.help", { host: certificate.host })} application={t("store.brandName")} closeLabel={t("store.certificate.cancel")}><div className="store-certificate">
        <dl>
          <div><dt>{t("store.certificate.source")}</dt><dd>{certificate.sourceName}</dd></div>
          <div><dt>{t("store.certificate.host")}</dt><dd>{certificate.host}</dd></div>
          <div><dt>{t("store.certificate.fingerprint")}</dt><dd><code>{formatCertificateFingerprint(certificate.fingerprint)}</code></dd></div>
        </dl>
        <p className="store-certificate__warning">{t("store.certificate.warning")}</p>
        {trustError ? <p className="store-source-error" role="alert">{t("store.certificate.failed")}</p> : null}
        <div className="store-certificate__actions">
          <Button variant="secondary" disabled={trusting} onClick={() => setCertificate(null)}>{t("store.certificate.cancel")}</Button>
          <Button variant="primary" disabled={trusting} onClick={() => void confirmCertificate()}>{trusting ? t("store.certificate.trusting") : t("store.certificate.trust")}</Button>
        </div>
      </div></RumahlModal> : null}
    </main>
  </>;
}
