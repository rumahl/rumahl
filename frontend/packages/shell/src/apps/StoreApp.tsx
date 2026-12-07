import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AppNavLayout, Button, Chip, GroupContainer, GroupRow, IconButton, RumahlInputGroup, RumahlModal, SidenavItem, SidenavSection, type MobileIslandNavItem } from "@rumahl/ui/components";
import { LoadingStatus } from "../components/LoadingStatus";
import { MobileNavBar } from "../components/MobileNavBar";
import { ArrowIcon, ArrowLeftIcon, GridIcon, InfoIcon, RefreshIcon, SearchIcon, SettingsIcon, ShieldIcon, SlidersIcon, SparkIcon, StoreIcon, WindowStackIcon } from "../icons";
import { useAppTopbarHost } from "../components/ProtectedWindow";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { appPath } from "../routing/paths";
import { useWindowLocation } from "../routing/window-location";
import { useAppCatalog } from "./AppCatalog";
import { useThemeTuning } from "../preferences/theme-tuning";
import { type InstalledApp } from "./client";
import { confirmStoreInstall, dismissStoreInstall, startStoreInstall, useInstallJobs, type InstallJob, type InstallMessages } from "./install-queue";
import { compareVersions, useStoreUpdates, type StoreUpdate } from "./updates";
import { autoUpdateEnabledFor, setAppAutoUpdate, useStoreUpdateSettings } from "../preferences/store-updates";
import { useFeature } from "../features/ShellFeatures";
import { fetchStoreDocument, fetchStoreIndex, formatCertificateFingerprint, StoreSourceError, StoreSourceNotFoundError, storeImageUrl, trustStoreCertificate, UntrustedCertificateError, useStoreSources, isDefaultStoreUrl, insecureSourceUrl, type StoreAppEntry, type StoreEditorial, type StoreEditorialCollection, type StoreEditorialFeature, type StoreSource, type StoreThemeEntry } from "../store/sources";
import { dismissToast, showToast } from "../shell/toasts";
import { installTheme, prepareThemeData, useThemeRegistry, type PreparedThemeInstall } from "../preferences/installed-themes";
import { useShellPreferences } from "../preferences/ShellPreferences";
import { useFullAccessThemes } from "../preferences/theme-policy";
import { ThemeSafetyError } from "../preferences/theme-safety";
import { ThemeConsent } from "../components/ThemeConsent";

interface SourceState {
  status: "loading" | "ready" | "error";
  apps: readonly StoreAppEntry[];
  themes: readonly StoreThemeEntry[];
  editorial?: StoreEditorial | undefined;
  /** Concrete failure so the UI can explain why a source is missing. */
  error?: string;
}

type SourceErrorKey =
  | "store.sourceError.notFound"
  | "store.sourceError.invalid"
  | "store.sourceError.tooLarge"
  | "store.sourceError.certificate"
  | "store.sourceError.http"
  | "store.sourceError.unavailable";

function sourceErrorKey(error?: string): SourceErrorKey {
  if (error === "not-found") return "store.sourceError.notFound";
  if (error === "invalid") return "store.sourceError.invalid";
  if (error === "too-large") return "store.sourceError.tooLarge";
  if (error === "certificate") return "store.sourceError.certificate";
  if (error?.startsWith("http-")) return "store.sourceError.http";
  return "store.sourceError.unavailable";
}

function sourceErrorDetail(error?: string): string | null {
  return error?.startsWith("http-") ? error.slice(5) : null;
}

type StoreView = "discover" | "all" | "library" | "categories" | "sources" | "themes" | "search";

const entryKey = (entry: StoreAppEntry) => `${entry.sourceId}:${entry.id}`;

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

const hueCache = new Map<string, number | null>();

function iconCoverage(image: HTMLImageElement): number {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = 32;
    canvas.height = 32;
    const context = canvas.getContext("2d", {willReadFrequently: true});
    if (!context) return 1;
    context.drawImage(image, 0, 0, 32, 32);
    const {data} = context.getImageData(0, 0, 32, 32);
    let opaque = 0;
    for (let index = 3; index < data.length; index += 4) {
      if ((data[index] ?? 0) > 220) opaque += 1;
    }
    return opaque / (32 * 32);
  } catch {
    return 1;
  }
}

function iconHue(image: HTMLImageElement): number | null {
  const canvas = document.createElement("canvas");
  canvas.width = 28;
  canvas.height = 28;
  const context = canvas.getContext("2d");
  if (!context) return null;
  try {
    context.drawImage(image, 0, 0, 28, 28);
    const {data} = context.getImageData(0, 0, 28, 28);
    const bins = new Array<number>(24).fill(0);
    for (let index = 0; index < data.length; index += 4) {
      const red = (data[index] ?? 0) / 255;
      const green = (data[index + 1] ?? 0) / 255;
      const blue = (data[index + 2] ?? 0) / 255;
      const max = Math.max(red, green, blue);
      const min = Math.min(red, green, blue);
      const chroma = max - min;
      const alpha = (data[index + 3] ?? 0) / 255;
      if (chroma < .11 || max < .18 || alpha < .55) continue;
      let segment = (red - green) / chroma + 4;
      if (max === red) segment = (green - blue) / chroma;
      else if (max === green) segment = (blue - red) / chroma + 2;
      const bin = Math.floor(((segment * 60 + 360) % 360) / 15);
      bins[bin] = (bins[bin] ?? 0) + chroma * chroma * alpha;
    }
    let best = 0;
    for (let index = 1; index < bins.length; index++) if ((bins[index] ?? 0) > (bins[best] ?? 0)) best = index;
    return (bins[best] ?? 0) < .5 ? null : best * 15 + 7;
  } catch {
    return null;
  }
}

function AppArtwork({ id, title, iconUrl, large = false, onHue }: { id: string; title: string; iconUrl?: string | null | undefined; large?: boolean; onHue?: (hue: number | null) => void }) {
  const [failed, setFailed] = useState(false);
  const [fit, setFit] = useState<"cover" | "contain">("cover");
  useEffect(() => { setFailed(false); setFit("cover"); }, [iconUrl]);
  const initial = title.trim().slice(0, 1).toLocaleUpperCase() || "·";
  const applyHue = (image: HTMLImageElement) => {
    if (!image.complete || !image.naturalWidth) return;
    const scope = image.closest<HTMLElement>("[data-app-accent]");
    const key = image.currentSrc || image.src;
    const hue = hueCache.has(key) ? hueCache.get(key) : iconHue(image);
    hueCache.set(key, hue ?? null);
    onHue?.(hue ?? null);
    if (!scope || hue === null || hue === undefined) return;
    scope.style.setProperty("--app-hue", String(hue));
    scope.style.setProperty("--app-saturation", "66%");
  };
  const attach = (image: HTMLImageElement | null) => {
    if (!image || !image.complete || !image.naturalWidth) return;
    applyHue(image);
    const ratio = image.naturalWidth / image.naturalHeight;
    const square = Number.isFinite(ratio) && Math.abs(ratio - 1) <= 0.03;
    setFit(square && iconCoverage(image) >= 0.82 ? "cover" : "contain");
  };
  return <span className={`store-art${large ? " store-art--large" : ""}`} data-app={id} aria-hidden="true">
    {iconUrl && !failed
      ? <img
          ref={attach}
          src={storeImageUrl(iconUrl)}
          alt=""
          loading="lazy"
          data-fit={fit}
          onLoad={(event) => {
            applyHue(event.currentTarget);
            const image = event.currentTarget;
            const ratio = image.naturalWidth / image.naturalHeight;
            const square = Number.isFinite(ratio) && Math.abs(ratio - 1) <= 0.03;
            setFit(square && iconCoverage(image) >= 0.82 ? "cover" : "contain");
          }}
          onError={() => setFailed(true)}
        />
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

function StoreAction({ entry, app, installing, busy, update, onInstall, onOpen, compact = false }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  update?: StoreUpdate | null | undefined;
  onInstall: (entry: StoreAppEntry, update?: boolean) => void;
  onOpen: (app: InstalledApp) => void;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const size = compact ? "sm" : "md";
  const variant = compact ? "secondary" : "primary";
  if (app && update) return <span className="store-action-pair">
    <Button variant="primary" size={size} loading={installing} disabled={busy} onClick={() => onInstall(entry, true)}>{installing ? t("store.updating") : t("store.update")}</Button>
    <Button variant="secondary" size={size} rightIcon={<ArrowIcon />} onClick={() => onOpen(app)}>{t("store.open")}</Button>
  </span>;
  if (app) return <Button variant={variant} size={size} rightIcon={<ArrowIcon />} onClick={() => onOpen(app)}>{t("store.open")}</Button>;
  return <Button variant={variant} size={size} loading={installing} disabled={busy} onClick={() => onInstall(entry)}>{installing ? t("store.installing") : t("store.install")}</Button>;
}

function StoreBrandMark() {
  return <svg viewBox="10 77 122 215" aria-hidden="true" xmlns="http://www.w3.org/2000/svg">
    <path d="M22 284 Q18 284 18 280 V171 C18 119 52 85 103 85 H120 Q124 85 124 89 V125 Q124 129 120 129 H107 C79 129 61 146 61 174 V280 Q61 284 57 284 Z" fill="currentColor" />
  </svg>;
}

function StoreCategoryGlyph({ category }: { category: string }) {
  const value = category.toLocaleLowerCase();
  let path;
  if (value.includes("product")) path = <><path d="M8 6.5h12" /><path d="M8 12h12" /><path d="M8 17.5h12" /><path d="M4 6.5h.01M4 12h.01M4 17.5h.01" /></>;
  else if (value.includes("util") || value.includes("tool")) path = <><path d="M4 7h16M4 12h16M4 17h16" /><circle cx="8" cy="7" r="2" /><circle cx="15" cy="12" r="2" /><circle cx="10" cy="17" r="2" /></>;
  else if (value.includes("media") || value.includes("music") || value.includes("video")) path = <><circle cx="12" cy="12" r="8.5" /><path d="m10 8.8 5 3.2-5 3.2Z" /></>;
  else if (value.includes("file") || value.includes("data") || value.includes("cloud")) path = <><path d="M3.5 7.5h6l2-2h9v13h-17Z" /><path d="M3.5 9.5h17" /></>;
  else if (value.includes("sync") || value.includes("backup")) path = <><path d="M4.5 10a7.5 7.5 0 0 1 13-3.6L20 9" /><path d="M20 4v5h-5" /><path d="M19.5 14a7.5 7.5 0 0 1-13 3.6L4 15" /><path d="M4 20v-5h5" /></>;
  else if (value.includes("home") || value.includes("automation")) path = <><path d="M4 11.5 12 5l8 6.5" /><path d="M6 10.5V20h12v-9.5" /><path d="M10 20v-5h4v5" /></>;
  else if (value.includes("secur") || value.includes("privacy")) path = <><path d="M12 3.5 19 6v6c0 4.4-3 7.5-7 8.5-4-1-7-4.1-7-8.5V6Z" /><path d="m9 12 2 2 4-4" /></>;
  else if (value.includes("design") || value.includes("creative")) path = <><path d="m4 20 4-1 10-10-3-3L5 16Z" /><path d="m13 6 3 3" /><path d="m4 20 1-4" /></>;
  else if (value.includes("educ") || value.includes("book")) path = <><path d="M4 5.5h6a2 2 0 0 1 2 2V20a2 2 0 0 0-2-2H4Z" /><path d="M20 5.5h-6a2 2 0 0 0-2 2V20a2 2 0 0 1 2-2h6Z" /></>;
  else if (value.includes("finance") || value.includes("budget")) path = <><path d="M4 19V9M10 19V5M16 19v-7M22 19H2" /></>;
  else if (value.includes("health") || value.includes("fit")) path = <><path d="M12 20s-7-4-7-9a4 4 0 0 1 7-2 4 4 0 0 1 7 2c0 5-7 9-7 9Z" /><path d="M8 12h2l1-2 2 4 1-2h2" /></>;
  else if (value.includes("life")) path = <><path d="M12 20s-7-4-7-9a4 4 0 0 1 7-2 4 4 0 0 1 7 2c0 5-7 9-7 9Z" /></>;
  else if (value.includes("game")) path = <><rect x="3.5" y="8" width="17" height="10" rx="4" /><path d="M8 11v4M6 13h4M15 12h.01M18 15h.01" /></>;
  else path = <><circle cx="12" cy="12" r="8.5" /><path d="M12 8v4l2.5 2.5" /></>;
  return <svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{path}</svg>;
}

function StoreShot({ entry, className, alt = "" }: { entry: StoreAppEntry; className: string; alt?: string }) {
  const [failed, setFailed] = useState(false);
  const screenshot = entry.screenshots[0];
  useEffect(() => setFailed(false), [screenshot]);
  return screenshot && !failed
    ? <img className={className} src={storeImageUrl(screenshot)} alt={alt} loading="lazy" onError={() => setFailed(true)} />
    : <span className={`${className} is-fallback`} aria-hidden="true"><AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large /></span>;
}

function StoreSectionHead({ kicker, title, action, id }: { kicker?: string | undefined; title: string; action?: ReactNode; id?: string }) {
  return <header className="store-section-head">
    <div>{kicker ? <p className="store-kicker">{kicker}</p> : null}<h2 id={id}>{title}</h2></div>
    {action}
  </header>;
}


function StoreListCard({ entry, app, installing, busy, onDetails, onInstall, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t } = useI18n();
  return <article className="store-list-card">
    <button type="button" className="store-list-card__main" onClick={() => onDetails(entry)}>
      <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
      <span className="store-list-card__copy">
        <span className="store-list-card__title"><strong>{entry.title}</strong>{entry.signed ? <span className="store-signed-mark" title={t("store.signedAndVerified")}><ShieldIcon aria-hidden="true" /></span> : null}</span>
        <span className="store-list-card__summary">{entry.summary || t("store.noDescription")}</span>
        <span className="store-list-card__meta">{entry.categories[0] ?? entry.sourceName} <span>·</span> v{entry.version}</span>
      </span>
    </button>
    <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} compact />
  </article>;
}

function StoreResultRow({ entry, app, installing, busy, onDetails, onInstall, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t } = useI18n();
  return <article className="store-row">
    <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
    <div className="store-row__copy">
      <div className="store-row__title"><h3>{entry.title}</h3>{app ? <span className="store-pill">{t("store.installedShort")}</span> : null}{entry.categories[0] ? <span className="store-tag">{entry.categories[0]}</span> : null}</div>
      <p>{entry.summary || t("store.noDescription")}</p>
      <small>{entry.sourceName} · v{entry.version}{entry.rating !== null ? ` · ${ratingLabel(entry.rating)}` : ""}</small>
    </div>
    <div className="store-row__actions">
      <Button variant="secondary" size="sm" onClick={() => onDetails(entry)}>{t("store.details")}</Button>
      <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} compact />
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
  const panel = useRef<HTMLDivElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const previousFocus = useRef<HTMLElement | null>(returnFocus ?? (typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const [failed, setFailed] = useState<string | null>(null);
  const current = images[index];
  const storeApp = typeof document === "undefined" ? null : document.querySelector<HTMLElement>(".store-app");
  const host = storeApp?.closest<HTMLElement>(".shell-window") ?? storeApp;
  const move = (next: number) => {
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
  return createPortal(<div className="store-lightbox" role="dialog" aria-modal="true" aria-label={`${t("store.screenshots")} ${title}`} ref={panel} onClick={(event) => { if (event.target === event.currentTarget) onClose(); }}>
    <button type="button" className="store-lightbox__close" ref={closeButton} aria-label={t("store.close")} onClick={onClose}>×</button>
    <div className="store-lightbox__canvas">
      {failed === current.src
        ? <p role="status">{t("store.imageUnavailable")}</p>
        : <img key={current.src} className="store-lightbox__image" src={current.src} alt={current.alt} onError={() => setFailed(current.src)} />}
    </div>
    {images.length > 1 ? <div className="store-lightbox__strip">
      <button type="button" className="store-lightbox__step" aria-label={t("store.previousImage")} onClick={() => move(index - 1)}><ArrowLeftIcon /></button>
      <div className="store-lightbox__thumbnails">
        {images.map((image, thumbIndex) => <button
          type="button"
          className="store-lightbox__thumb"
          key={`${image.src}:${thumbIndex}`}
          aria-label={image.alt}
          aria-current={thumbIndex === index ? "true" : undefined}
          onClick={() => move(thumbIndex)}
        ><img src={image.src} alt="" loading="lazy" /></button>)}
      </div>
      <button type="button" className="store-lightbox__step" aria-label={t("store.nextImage")} onClick={() => move(index + 1)}><ArrowIcon /></button>
    </div> : null}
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
      <div className="store-list-grid store-developer-grid">
        {entries.map((entry) => <StoreListCard key={entryKey(entry)} entry={entry} app={installed(entry)} installing={installing === entryKey(entry)} busy={busy} onDetails={onDetails} onInstall={onInstall} onOpen={onOpen} />)}
      </div>
    </section>
  </div>;
}

function StoreShotCarousel({ entry, onOpen }: {
  entry: StoreAppEntry;
  onOpen: (event: React.MouseEvent<HTMLButtonElement>, index: number) => void;
}) {
  const { t } = useI18n();
  const viewport = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(0);
  const shots = entry.screenshots;

  const scrollTo = (index: number) => {
    const node = viewport.current;
    const slide = node?.children[index] as HTMLElement | undefined;
    if (!node || !slide) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    node.scrollTo({left: slide.offsetLeft, behavior: reduced ? "auto" : "smooth"});
  };
  const update = () => {
    const node = viewport.current;
    if (!node) return;
    let best = 0;
    let distance = Number.POSITIVE_INFINITY;
    for (const [index, child] of Array.from(node.children).entries()) {
      const value = Math.abs((child as HTMLElement).offsetLeft - node.scrollLeft);
      if (value < distance) { distance = value; best = index; }
    }
    setActive(best);
  };

  return <section className="store-shots" aria-label={t("store.screenshots")}>
    <h2 className="store-shots__title">{t("store.screenshots")}</h2>
    <div className="store-shots__viewport" ref={viewport} onScroll={update}>
      {shots.map((shot, index) => <div className="store-shots__slide" key={shot}>
        <button
          type="button"
          className="store-shots__visual"
          onClick={(event) => onOpen(event, index)}
          aria-label={t("store.screenshotAlt", { title: entry.title, index: index + 1 })}
        >
          <img src={storeImageUrl(shot)} alt="" loading={index === 0 ? "eager" : "lazy"} />
        </button>
      </div>)}
    </div>
    {shots.length > 1 ? <div className="store-web-controls">
      <div className="store-web-dots" aria-label={t("store.screenshots")}>
        {shots.map((shot, index) => <button
          key={shot}
          type="button"
          aria-current={index === active ? "true" : undefined}
          aria-label={t("store.coverSlide", { index: index + 1, count: shots.length })}
          onClick={() => scrollTo(index)}
        >
          <span className={index === active ? "store-web-dot is-active" : "store-web-dot"} />
        </button>)}
      </div>
      <div className="store-web-arrows">
        <IconButton label={t("store.railPrevious")} size="xs" shape="circle" variant="ghost" onClick={() => scrollTo(Math.max(0, active - 1))}><ArrowLeftIcon /></IconButton>
        <IconButton label={t("store.railNext")} size="xs" shape="circle" variant="ghost" onClick={() => scrollTo(Math.min(shots.length - 1, active + 1))}><ArrowIcon /></IconButton>
      </div>
    </div> : null}
  </section>;
}

function StoreDetail({ entry, app, source, sources, more, installing, busy, update, backLabel, shareServices, onShareServicesChange, onSource, onSelectSource, onBack, onDetails, onDeveloper, onInstall, onOpen }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  source: StoreSource | undefined;
  sources: readonly StoreAppEntry[];
  more: readonly StoreAppEntry[];
  installing: boolean;
  busy: boolean;
  update?: StoreUpdate | null | undefined;
  backLabel: string;
  shareServices: boolean;
  onShareServicesChange: (value: boolean) => void;
  onSource: () => void;
  onSelectSource: (entry: StoreAppEntry) => void;
  onBack: () => void;
  onDetails: (entry: StoreAppEntry) => void;
  onDeveloper: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry, update?: boolean) => void;
  onOpen: (app: InstalledApp) => void;
}) {
  const { t, locale } = useI18n();
  const [shotIndex, setShotIndex] = useState<number | null>(null);
  const shotOpener = useRef<HTMLButtonElement | null>(null);
  const closeShot = () => {
    setShotIndex(null);
    requestAnimationFrame(() => shotOpener.current?.focus());
  };
  useEffect(() => setShotIndex(null), [entry]);
  const sourceHost = source ? new URL(source.url).hostname : null;
  const sourceInsecure = source ? insecureSourceUrl(source.url) : false;
  const developerApps = entry.publisher.trim() ? more.filter((item) => item.publisher.trim() === entry.publisher.trim()) : [];
  const openShot = (event: React.MouseEvent<HTMLButtonElement>, index: number) => {
    shotOpener.current = event.currentTarget;
    setShotIndex(index);
  };
  return <div className="store-detail-page" data-app-accent>
    <div className="store-detail-bar">
      <Button variant="ghost" size="sm" leftIcon={<ArrowLeftIcon />} onClick={onBack}>{t("store.backTo", { place: backLabel })}</Button>
      <Button variant="ghost" size="sm" onClick={onSource}>{entry.sourceName}<ArrowIcon aria-hidden="true" /></Button>
    </div>

    <header className="store-app-head store-app-head--artwork">
      {entry.iconUrl ? <img className="store-app-head__wash" src={storeImageUrl(entry.iconUrl)} alt="" aria-hidden="true" /> : null}
      <div className="store-app-head__identity">
        <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large />
        <div className="store-app-head__copy">
          <p className="store-app-head__eyebrow">
            <span>{entry.categories[0] ?? t("store.category")}</span>
            <span>·</span>
            <span>v{entry.version}</span>
            {entry.fullAccess ? <><span>·</span><span className="store-app-head__warning">{t("store.fullAccessBadge")}</span></> : null}
          </p>
          <h1>{entry.title}{app ? <span className="store-pill">{t("store.installedShort")}</span> : null}</h1>
          <p className="store-app-head__tagline">{entry.summary || t("store.noDescription")}</p>
          {update ? <p className="store-update-note">{t("store.updateAvailable", { version: update.version, installed: update.installedVersion })}</p> : null}
          <button type="button" className="store-developer-link" onClick={() => onDeveloper(entry)}>{publisherLabel(entry)}</button>
        </div>
        <div className="store-app-head__actions">
          <StoreAction entry={entry} app={app} installing={installing} busy={busy} update={update} onInstall={onInstall} onOpen={onOpen} />
        </div>
      </div>
    </header>

    <label className="store-share-services">
      <input
        type="checkbox"
        checked={shareServices}
        onChange={(event) => onShareServicesChange(event.target.checked)}
      />
      <span>
        <strong>{t("store.shareServices")}</strong>
        <small>{t("store.shareServicesHelp")}</small>
      </span>
    </label>

    {sources.length > 1 ? <div className="store-source-picker">
      <span className="store-source-picker__label">{t("store.availableFrom", { count: sources.length })}</span>
      <div className="store-source-picker__list">
        {sources.map((choice) => <button
          key={choice.sourceId}
          type="button"
          className="store-source-picker__item"
          aria-pressed={choice.sourceId === entry.sourceId}
          onClick={() => onSelectSource(choice)}
        >
          <span>{choice.sourceName}</span>
          <small>v{choice.version}</small>
        </button>)}
      </div>
    </div> : null}

    <dl className="store-app-metadata">
      <div><dt>{t("store.labelVersion")}</dt><dd>v{entry.version}</dd></div>
      <div><dt>{t("store.category")}</dt><dd>{entry.categories[0] ?? "—"}</dd></div>
      <div><dt>{t("store.runtime")}</dt><dd>{t("store.runsLocally")}</dd></div>
      <div><dt>{t("store.developer")}</dt><dd>{entry.publisher || "—"}</dd></div>
      <div><dt>{t("store.labelSource")}</dt><dd>{entry.sourceName}</dd></div>
      <div><dt>{t("store.compatibility")}</dt><dd>rumahl OS</dd></div>
    </dl>

    {entry.screenshots.length
      ? <StoreShotCarousel entry={entry} onOpen={openShot} />
      : <section className="store-shots store-shots--empty" aria-label={t("store.screenshots")}>
        <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} large />
        <strong>{entry.title}</strong>
        <span>{t("store.noDescription")}</span>
      </section>}

    {entry.fullAccess ? <p className="store-full-access-warning">
      <strong>{t("store.fullAccessTitle")}</strong>{" "}
      {t("store.fullAccessWarning", { title: entry.title })}{" "}
      {t("store.fullAccessLiability")}
    </p> : null}

    <div className="store-product__layout">
      <main className="store-product__main">
        <section className="store-panel">
          <p className="store-panel__kicker">{t("store.about")}</p>
          <h2>{entry.title}</h2>
          <p className="store-description">{entry.description || entry.summary || t("store.noDescription")}</p>
        </section>

        {entry.releaseNotes ? <section className="store-panel">
          <p className="store-panel__kicker">{t("store.whatsNew")}</p>
          <h2>v{entry.version}</h2>
          <p className="store-description">{entry.releaseNotes}</p>
        </section> : null}

        <section className="store-panel">
          <div className="store-panel__head"><h2>{t("store.permissions")}</h2><span className="store-empty-note">{entry.permissions.length ? t("store.declared") : t("store.nothingRequested")}</span></div>
          <p>{t("store.permissionsHelp")}</p>
          {entry.permissions.length ? <div className="store-tags">{entry.permissions.map((permission) => <span key={permission}>{permission}</span>)}</div> : null}
        </section>

        {developerApps.length ? <section className="store-panel">
          <button type="button" className="store-developer-panel-link" onClick={() => onDeveloper(entry)}><span><span className="store-panel__kicker">{t("store.developer")}</span><strong>{publisherLabel(entry)}</strong></span><ArrowIcon aria-hidden="true" /></button>
          <p>{t("store.moreByDeveloper")}</p>
          <div className="store-more-grid">{developerApps.slice(0, 3).map((item) => <button type="button" className="store-more-card" key={entryKey(item)} onClick={() => onDetails(item)}><AppArtwork id={item.id} title={item.title} iconUrl={item.iconUrl} /><span><strong>{item.title}</strong><small>{item.categories[0] ?? item.sourceName}</small></span></button>)}</div>
        </section> : null}

        {more.filter((item) => !developerApps.includes(item)).length ? <section className="store-panel">
          <div className="store-panel__head"><h2>{t("store.moreFrom", { source: entry.sourceName })}</h2></div>
          <div className="store-more-grid">{more.filter((item) => !developerApps.includes(item)).slice(0, 3).map((item) => <button type="button" className="store-more-card" key={entryKey(item)} onClick={() => onDetails(item)}>
            <AppArtwork id={item.id} title={item.title} iconUrl={item.iconUrl} />
            <span><strong>{item.title}</strong><small>{item.categories[0] ?? item.sourceName}</small></span>
          </button>)}</div>
        </section> : null}
      </main>

      <aside className="store-product__aside">
        <div className="store-install-panel">
          <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} />
          <p className="store-install-note"><ShieldIcon aria-hidden="true" />{t("store.signedAndVerified")}</p>
        </div>
        <div className="store-package-panel">
          <div className="store-package-panel__head"><span><InfoIcon aria-hidden="true" /></span><strong>{t("store.sourcePackage")}</strong></div>
          <GroupContainer>
            <GroupRow title={t("store.labelSource")} value={entry.sourceName} description={[sourceHost, sourceInsecure ? "HTTP" : null].filter(Boolean).join(" · ") || undefined} />
            <GroupRow title={t("store.labelPublisher")} value={entry.publisher || "—"} />
            {entry.sourceUrl ? <GroupRow title={t("store.sourceCode")} value={<a href={entry.sourceUrl} rel="noreferrer">GitHub ↗</a>} /> : null}
            {entry.rating !== null ? <GroupRow title={t("store.labelRating")} value={ratingLabel(entry.rating)} /> : null}
            {entry.downloads !== null ? <GroupRow title={t("store.labelDownloads")} value={downloadsLabel(locale, entry.downloads)} /> : null}
            <GroupRow title={t("store.labelAppId")} description={entry.id} />
          </GroupContainer>
        </div>
        <div className="store-trust"><ShieldIcon aria-hidden="true" /><div><strong>{t("store.trustedPackages")}</strong><p>{t("store.trustedPackagesHelp")}</p></div></div>
      </aside>
    </div>

    {shotIndex !== null ? <StoreLightbox images={entry.screenshots.map((shot, index) => ({ src: storeImageUrl(shot), alt: t("store.screenshotAlt", { title: entry.title, index: index + 1 }) }))} index={shotIndex} onIndexChange={setShotIndex} onClose={closeShot} title={entry.title} returnFocus={shotOpener.current} /> : null}
  </div>;
}

function StoreWebListCard({ entry, onDetails }: { entry: StoreAppEntry; onDetails: (entry: StoreAppEntry) => void }) {
  const { t } = useI18n();
  return <button type="button" className="store-web-list-card" data-app-accent onClick={() => onDetails(entry)}>
    <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
    <span className="store-web-list-card__copy">
      <span className="store-web-list-card__title"><strong>{entry.title}</strong>{entry.signed ? <span className="store-signed-mark" title={t("store.signedAndVerified")}><ShieldIcon aria-hidden="true" /></span> : null}</span>
      <span>{entry.summary || t("store.noDescription")}</span>
    </span>
    <span className="store-web-pill">{t("store.view")}</span>
  </button>;
}

function StoreWebCollectionCard({ title, summary, apps, index, onSelect }: {
  title: string;
  summary: string;
  apps: readonly StoreAppEntry[];
  index: number;
  onSelect: () => void;
}) {
  return <button type="button" className={`store-web-collection store-web-collection--${index % 3}`} onClick={onSelect}>
    <span className="store-web-collection__icons" aria-hidden="true">
      {apps.slice(0, 4).map((entry) => <AppArtwork key={entryKey(entry)} id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />)}
    </span>
    <span className="store-web-collection__arrow" aria-hidden="true"><ArrowIcon /></span>
    <span className="store-web-collection__body">
      <strong>{title}</strong>
      <span>{summary}</span>
    </span>
  </button>;
}

function StoreWebThemeCard({ theme, onSelect, installed = false, active = false }: {
  theme: StoreThemeEntry;
  onSelect?: (theme: StoreThemeEntry) => void;
  installed?: boolean;
  active?: boolean;
}) {
  const { t } = useI18n();
  const content = <>
    <span className="store-web-theme__preview">
      {theme.iconUrl ? <img src={storeImageUrl(theme.iconUrl)} alt="" loading="lazy" /> : <span aria-hidden="true">Aa</span>}
    </span>
    <span className="store-web-theme__body">
      <strong>{theme.title}</strong>
      <span>{theme.summary || t("store.noDescription")}</span>
      <small>{theme.modes.join(" · ") || t("store.themeModes")}</small>
      {installed ? <span className="store-web-theme__badge" data-active={active ? "true" : undefined}>{active ? t("themes.active") : t("store.themeInstalled")}</span> : null}
    </span>
  </>;
  return onSelect
    ? <button type="button" className="store-web-theme" onClick={() => onSelect(theme)}>{content}</button>
    : <article className="store-web-theme">{content}</article>;
}

function StoreDiscoverHome({ entries, featured, popular, recent, categories, collections, themes, feature, featureApps, installed, onDetails, onCategory, onBrowseAll, onCollections, onManageThemes, onFeatureTarget }: {
  entries: readonly StoreAppEntry[];
  featured: readonly StoreAppEntry[];
  popular: readonly StoreAppEntry[];
  recent: readonly StoreAppEntry[];
  categories: readonly string[];
  collections: readonly StoreEditorialCollection[];
  themes: readonly StoreThemeEntry[];
  feature: StoreEditorialFeature | null;
  featureApps: readonly StoreAppEntry[];
  installing: string | null;
  busy: boolean;
  installed: (entry: StoreAppEntry) => InstalledApp | undefined;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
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
  const [playing, setPlaying] = useState(true);
  const [progress, setProgress] = useState(0);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  useEffect(() => setSlide(0), [slideKey]);
  useEffect(() => setProgress(0), [slide]);
  useEffect(() => {
    if (!playing || hovered || focused || slides.length < 2 || typeof window === "undefined") return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const started = performance.now();
    const timer = window.setInterval(() => {
      const value = (performance.now() - started) / 6000;
      setProgress(Math.min(value, 1));
      if (value >= 1) setSlide((current) => (current + 1) % slides.length);
    }, 50);
    return () => window.clearInterval(timer);
  }, [playing, hovered, focused, slides.length, slide]);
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

  return <div className="store-web">
    <header className="store-web-head">
      <h1>{t("store.discover")}<span>.</span></h1>
      <p>{t("store.discoverSubtitle")}</p>
      <nav className="store-category-strip" aria-label={t("store.allApps")}>
        <button type="button" className="store-category-chip" onClick={onBrowseAll}>
          <StoreCategoryGlyph category="All apps" />{t("store.allApps")}
        </button>
        {categories.map((category) => <button key={category} type="button" className="store-category-chip" onClick={() => onCategory(category)}>
          <StoreCategoryGlyph category={category} />{category}
        </button>)}
      </nav>
    </header>

    {current ? <section
      id="store-spotlight"
      className="store-web-section store-web-spotlight"
      aria-roledescription="carousel"
      aria-label={t("store.spotlight")}
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      onFocusCapture={() => setFocused(true)}
      onBlurCapture={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false); }}
    >
      <StoreSectionHead title={t("store.spotlight")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.browseFeatured")}</Button>} />
      <button type="button" className="store-web-spotlight__card" data-app-accent onClick={() => onDetails(current)}>
        {current.screenshots[0] ? <img className="store-web-spotlight__wash" src={storeImageUrl(current.screenshots[0])} alt="" aria-hidden="true" /> : null}
        <span className="store-web-spotlight__scrim" aria-hidden="true" />
        {current.screenshots[0] ? <span className="store-web-spotlight__media"><img src={storeImageUrl(current.screenshots[0])} alt="" /></span> : null}
        <span className="store-web-spotlight__copy">
          <AppArtwork id={current.id} title={current.title} iconUrl={current.iconUrl} large />
          <span className="store-web-kicker">{[current.categories[0] ?? null, current.publisher || current.sourceName].filter(Boolean).join(" · ")}</span>
          <strong className="store-web-spotlight__title">{current.title}</strong>
          {current.summary ? <span className="store-web-spotlight__summary">{current.summary}</span> : null}
        </span>
        <span className="store-web-spotlight__open" aria-hidden="true"><ArrowIcon /></span>
      </button>
      {slides.length > 1 ? <div className="store-web-controls">
        <div className="store-web-dots" aria-label={t("store.spotlight")}>
          {slides.map((entry, dotIndex) => <button
            key={entryKey(entry)}
            type="button"
            aria-current={dotIndex === index ? "true" : undefined}
            aria-label={t("store.coverSlide", { index: dotIndex + 1, count: slides.length })}
            onClick={() => { setProgress(0); setSlide(dotIndex); }}
          >
            <span className={dotIndex === index ? "store-web-dot is-active" : "store-web-dot"}>
              {dotIndex === index ? <i style={{width: `${Math.round(progress * 100)}%`}} /> : null}
            </span>
          </button>)}
        </div>
        <div className="store-web-arrows">
          <IconButton label={playing ? t("store.pauseSpotlight") : t("store.playSpotlight")} size="xs" shape="circle" variant="ghost" onClick={() => { setProgress(0); setPlaying((value) => !value); }}>
            {playing ? <svg viewBox="0 0 20 20" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true"><path d="M7.5 5.5v9M12.5 5.5v9" /></svg> : <svg viewBox="0 0 20 20" width="15" height="15" fill="currentColor" aria-hidden="true"><path d="M7 5.2v9.6a.8.8 0 0 0 1.2.7l7.6-4.8a.8.8 0 0 0 0-1.4L8.2 4.5A.8.8 0 0 0 7 5.2Z" /></svg>}
          </IconButton>
          <IconButton label={t("store.previousFeatured")} size="xs" shape="circle" variant="ghost" onClick={() => move(index - 1)}><ArrowLeftIcon /></IconButton>
          <IconButton label={t("store.nextFeatured")} size="xs" shape="circle" variant="ghost" onClick={() => move(index + 1)}><ArrowIcon /></IconButton>
        </div>
      </div> : null}
    </section> : null}

    {ready.length ? <section className="store-web-section">
      <StoreSectionHead title={t("store.readyToInstall")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allInstallable")}</Button>} />
      <div className="store-web-list-grid">
        {ready.map((entry) => <StoreWebListCard key={entryKey(entry)} entry={entry} onDetails={onDetails} />)}
      </div>
    </section> : null}

    {rail.length ? <StorePreviewRail entries={rail} onDetails={onDetails} onBrowseAll={onBrowseAll} /> : null}

    {cards.length ? <section className="store-web-section">
      <StoreSectionHead title={t("store.collections")} action={<Button variant="ghost" size="sm" onClick={onCollections} rightIcon={<ArrowIcon />}>{t("store.allCollections")}</Button>} />
      <div className="store-web-collections">
        {cards.map((card, cardIndex) => <StoreWebCollectionCard
          key={card.id}
          title={card.title}
          summary={card.summary}
          apps={appsFor(card.category)}
          index={cardIndex}
          onSelect={() => card.category ? onCategory(card.category) : onBrowseAll()}
        />)}
      </div>
    </section> : null}

    {(popular.length || recent.length) ? <div className="store-web-columns">
      {popular.length ? <section>
        <StoreSectionHead title={t("store.popularPicks")} />
        <div className="store-web-list-grid">{popular.slice(0, 4).map((entry) => <StoreWebListCard key={entryKey(entry)} entry={entry} onDetails={onDetails} />)}</div>
      </section> : null}
      {recent.length ? <section>
        <StoreSectionHead title={t("store.newArrivals")} />
        <div className="store-web-list-grid">{recent.slice(0, 4).map((entry) => <StoreWebListCard key={entryKey(entry)} entry={entry} onDetails={onDetails} />)}</div>
      </section> : null}
    </div> : null}

    {themes.length ? <section className="store-web-section">
      <StoreSectionHead title={t("store.themesForShell")} action={<Button variant="ghost" size="sm" onClick={onManageThemes} rightIcon={<ArrowIcon />}>{t("store.manageThemes")}</Button>} />
      <div className="store-web-themes">
        {themes.slice(0, 3).map((theme) => <StoreWebThemeCard key={`${theme.sourceId}:${theme.id}`} theme={theme} />)}
      </div>
    </section> : null}

    {feature ? <section className="store-web-feature">
      <div className="store-web-feature__copy">
        <p className="store-kicker">{feature.eyebrow}</p>
        <h2>{feature.title}</h2>
        <p>{feature.summary}</p>
        <Button variant="primary" onClick={onFeatureTarget}>{feature.cta}</Button>
      </div>
      {featureApps[0]?.screenshots[0] ? <div className="store-web-feature__media"><img src={storeImageUrl(featureApps[0].screenshots[0])} alt="" loading="lazy" /></div> : null}
    </section> : null}
  </div>;
}

function StoreThemes({ themes, onManage }: { themes: readonly StoreThemeEntry[]; onManage: () => void }) {
  const { t } = useI18n();
  const { live } = useShell();
  const settings = useShellPreferences();
  const registry = useThemeRegistry();
  const fullAccessAllowed = useFullAccessThemes(live);
  const [mode, setMode] = useState("");
  const [style, setStyle] = useState("");
  const [selected, setSelected] = useState<StoreThemeEntry | null>(null);
  const [installing, setInstalling] = useState<string | null>(null);
  const [themeError, setThemeError] = useState<string | null>(null);
  const [pendingApply, setPendingApply] = useState<string | null>(null);
  const [consent, setConsent] = useState<{ entry: StoreThemeEntry; prepared: PreparedThemeInstall } | null>(null);

  const installedId = (id: string) => registry.some((theme) => theme.id === id);
  const activeThemeId = settings.preferences?.[settings.scope].shellTheme ?? null;

  // The reload prompt waits until the preference is really stored, exactly like
  // the theme manager on the appearance page.
  useEffect(() => {
    if (!pendingApply || activeThemeId !== pendingApply) return;
    setPendingApply(null);
    showToast({
      id: "store-theme-reload",
      title: t("theme.reloadTitle"),
      message: t("theme.reloadBody"),
      variant: "info",
      duration: null,
      buttons: [
        { label: t("reload.now"), variant: "primary", onClick: () => window.location.reload() },
        { label: t("reload.later"), onClick: () => dismissToast("store-theme-reload") }
      ]
    });
  }, [pendingApply, activeThemeId, t]);

  const applyTheme = (id: string) => {
    if (activeThemeId === id) return;
    settings.saveTheme(settings.scope, id);
    setPendingApply(id);
  };

  const finishInstall = (entry: StoreThemeEntry, prepared: PreparedThemeInstall, execution: "sandbox" | "trusted") => {
    const theme = installTheme(prepared.data, "store", {
      execution,
      ...(prepared.codeHash ? { codeHash: prepared.codeHash } : {})
    });
    setThemeError(null);
    applyTheme(theme.id);
    setSelected(entry);
  };

  const installEntry = async (entry: StoreThemeEntry) => {
    if (!entry.packageUrl || !live) return;
    setInstalling(entry.id);
    setThemeError(null);
    try {
      const data = await fetchStoreDocument(live.request, entry.packageUrl, AbortSignal.timeout(30_000));
      const prepared = await prepareThemeData(data);
      const runtime = prepared.theme.runtime ?? "shell";
      if (!prepared.theme.code || runtime === "sandbox") finishInstall(entry, prepared, "sandbox");
      else setConsent({ entry, prepared });
    } catch (failure) {
      setThemeError(failure instanceof ThemeSafetyError
        ? failure.report.issues.map((issue) => issue.message).join(" ")
        : t("store.themeInstallFailed"));
    } finally {
      setInstalling(null);
    }
  };
  const modes = useMemo(() => [...new Set(themes.flatMap((theme) => theme.modes.map((value) => value.toLowerCase())))].sort(), [themes]);
  const styles = useMemo(() => [...new Set(themes.flatMap((theme) => theme.categories))].sort((left, right) => left.localeCompare(right)), [themes]);
  const visible = themes.filter((theme) =>
    (!mode || theme.modes.some((value) => value.toLowerCase() === mode))
    && (!style || theme.categories.includes(style)));
  const modeLabel = (value: string) => value === "light" ? t("store.lightTheme") : value === "dark" ? t("store.darkTheme") : value;
  return <div className="store-themes-page">
    {modes.length > 1 || styles.length > 1 ? <div className="store-themes-filters">
      {modes.length > 1 ? <>
        <Chip selected={!mode} onClick={() => setMode("")}>{t("store.allModes")}</Chip>
        {modes.map((value) => <Chip key={value} selected={mode === value} onClick={() => setMode(mode === value ? "" : value)}>{modeLabel(value)}</Chip>)}
      </> : null}
      {styles.length > 1 ? <>
        <span className="store-themes-filters__divider" aria-hidden="true" />
        <Chip selected={!style} onClick={() => setStyle("")}>{t("store.allStyles")}</Chip>
        {styles.map((value) => <Chip key={value} selected={style === value} onClick={() => setStyle(style === value ? "" : value)}>{value}</Chip>)}
      </> : null}
    </div> : null}
    {visible.length
      ? <div className="store-web-themes">{visible.map((theme) => <StoreWebThemeCard key={`${theme.sourceId}:${theme.id}`} theme={theme} onSelect={setSelected} installed={installedId(theme.id)} active={activeThemeId === theme.id} />)}</div>
      : <section className="store-empty">
        <h2>{themes.length ? t("store.noThemeMatches") : t("store.noThemes")}</h2>
        <p>{themes.length ? t("store.noThemeMatchesHelp") : t("store.noThemesHelp")}</p>
        {themes.length ? <Button variant="secondary" onClick={() => { setMode(""); setStyle(""); }}>{t("store.showAllThemes")}</Button> : null}
      </section>}
    <div className="store-panel">
      <div className="store-panel__head"><h3>{t("store.manageThemes")}</h3><Button variant="secondary" size="sm" onClick={onManage} rightIcon={<ArrowIcon />}>{t("store.manageThemes")}</Button></div>
      <p>{t("store.themesHelp")}</p>
    </div>
    {selected ? <RumahlModal open kind="window" onClose={() => { setSelected(null); setThemeError(null); }} title={selected.title} description={selected.summary || t("store.noDescription")} application={t("store.brandName")} closeLabel={t("store.close")}>
      {selected.iconUrl ? <img className="store-theme-detail__preview" src={storeImageUrl(selected.iconUrl)} alt="" /> : null}
      <p className="store-theme-detail__meta">{[selected.modes.join(" · "), selected.categories.join(" · ")].filter(Boolean).join(" · ")}</p>
      {selected.description ? <p className="store-theme-detail__copy">{selected.description}</p> : null}
      <p className="store-theme-detail__byline">
        {[selected.version ? `v${selected.version}` : null, selected.author, selected.sourceName].filter(Boolean).join(" · ")}
      </p>
      {themeError ? <p className="store-theme-detail__error" role="alert">{themeError}</p> : null}
      <div className="store-theme-detail__actions">
        <Button variant="secondary" onClick={() => { setSelected(null); setThemeError(null); onManage(); }}>{t("store.manageThemes")}</Button>
        {installedId(selected.id)
          ? activeThemeId === selected.id
            ? <Button variant="primary" disabled>{t("themes.active")}</Button>
            : <Button variant="primary" onClick={() => applyTheme(selected.id)}>{t("themes.apply")}</Button>
          : selected.packageUrl
            ? <Button variant="primary" loading={installing === selected.id} disabled={!live} onClick={() => void installEntry(selected)}>{t("store.themeInstall")}</Button>
            : <span className="store-theme-detail__note">{t("store.themeNoPackage")}</span>}
      </div>
    </RumahlModal> : null}
    {consent ? <ThemeConsent
      theme={consent.prepared.theme}
      codeHash={consent.prepared.codeHash}
      allowFullAccess={fullAccessAllowed}
      onCancel={() => setConsent(null)}
      onChoose={(execution) => {
        const current = consent;
        setConsent(null);
        finishInstall(current.entry, current.prepared, execution);
      }}
    /> : null}
  </div>;
}

function StorePreviewRail({ entries, onDetails, onBrowseAll }: {
  entries: readonly StoreAppEntry[];
  onDetails: (entry: StoreAppEntry) => void;
  onBrowseAll: () => void;
}) {
  const { t } = useI18n();
  const viewport = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(0);
  const [progress, setProgress] = useState(0);
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);

  const scrollTo = (index: number) => {
    const node = viewport.current;
    const slide = node?.children[index] as HTMLElement | undefined;
    if (!node || !slide) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    node.scrollTo({left: slide.offsetLeft, behavior: reduced ? "auto" : "smooth"});
  };
  const update = () => {
    const node = viewport.current;
    if (!node) return;
    let best = 0;
    let distance = Number.POSITIVE_INFINITY;
    for (const [index, child] of Array.from(node.children).entries()) {
      const value = Math.abs((child as HTMLElement).offsetLeft - node.scrollLeft);
      if (value < distance) { distance = value; best = index; }
    }
    setActive(best);
  };

  useEffect(() => setProgress(0), [active]);
  useEffect(() => {
    if (entries.length < 2 || hovered || focused || typeof window === "undefined") return;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const started = performance.now();
    const timer = window.setInterval(() => {
      const value = (performance.now() - started) / 6000;
      setProgress(Math.min(value, 1));
      if (value >= 1) scrollTo((active + 1) % entries.length);
    }, 50);
    return () => window.clearInterval(timer);
  }, [entries.length, active, hovered, focused]);

  return <section className="store-preview-rail" aria-labelledby="store-preview-title">
    <StoreSectionHead id="store-preview-title" title={t("store.exploreMore")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allApps")}</Button>} />
    <div
      className="store-preview__viewport"
      ref={viewport}
      onScroll={update}
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      onFocusCapture={() => setFocused(true)}
      onBlurCapture={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(false); }}
    >
      {entries.map((entry) => <div className="store-preview__slide" key={entryKey(entry)}>
        <button type="button" className="store-preview-card" data-app-accent onClick={() => onDetails(entry)}>
          {entry.screenshots[0] ? <img className="store-preview-card__wash" src={storeImageUrl(entry.screenshots[0])} alt="" loading="lazy" /> : null}
          <span className="store-preview-card__scrim" aria-hidden="true" />
          {entry.screenshots[0] ? <span className="store-preview-card__media"><img src={storeImageUrl(entry.screenshots[0])} alt="" loading="lazy" /></span> : null}
          <span className="store-preview-card__copy">
            <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
            <strong>{entry.title}</strong>
            <span className="store-preview-card__summary">{entry.summary || t("store.noDescription")}</span>
          </span>
          <span className="store-preview-card__arrow" aria-hidden="true"><ArrowIcon /></span>
        </button>
      </div>)}
    </div>
    {entries.length > 1 ? <div className="store-web-controls">
      <div className="store-web-dots" aria-label={t("store.exploreMore")}>
        {entries.map((entry, index) => <button
          key={entryKey(entry)}
          type="button"
          aria-current={index === active ? "true" : undefined}
          aria-label={t("store.coverSlide", { index: index + 1, count: entries.length })}
          onClick={() => { setProgress(0); scrollTo(index); }}
        >
          <span className={index === active ? "store-web-dot is-active" : "store-web-dot"}>
            {index === active ? <i style={{width: `${Math.round(progress * 100)}%`}} /> : null}
          </span>
        </button>)}
      </div>
      <div className="store-web-arrows">
        <IconButton label={t("store.railPrevious")} size="xs" shape="circle" variant="ghost" onClick={() => scrollTo(Math.max(0, active - 1))}><ArrowLeftIcon /></IconButton>
        <IconButton label={t("store.railNext")} size="xs" shape="circle" variant="ghost" onClick={() => scrollTo(Math.min(entries.length - 1, active + 1))}><ArrowIcon /></IconButton>
      </div>
    </div> : null}
  </section>;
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
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const [reload, setReload] = useState(0);
  const [fullAccess, setFullAccess] = useState<StoreAppEntry | null>(null);
  const [unsignedAccepted, setUnsignedAccepted] = useState(false);
  const [shareServices, setShareServices] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const installJobs = useInstallJobs();
  const updateSettings = useStoreUpdateSettings();
  const updateState = useStoreUpdates();
  const activeInstall = installJobs.find((job) => job.phase === "preparing" || job.phase === "installing");
  const installing = activeInstall?.key ?? null;
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [developerKey, setDeveloperKey] = useState<string | null>(null);
  const [developerOriginKey, setDeveloperOriginKey] = useState<string | null>(null);
  const [certificate, setCertificate] = useState<{ host: string; fingerprint: string; sourceName: string } | null>(null);
  const [trusting, setTrusting] = useState(false);
  const [trustError, setTrustError] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  const searchFieldRef = useRef<HTMLDivElement>(null);
  const deepLinkHandled = useRef(false);
  const returnScroll = useRef<number | null>(null);
  const fullscreen = windowLocation !== null && state.windows.some((window) => window.location === windowLocation && window.fullscreen === true);

  useEffect(() => {
    if (!live) {
      setStates({});
      return;
    }
    const controller = new AbortController();
    const enabled = sources.sources.filter((source) => source.enabled);
    setStates((previous) => Object.fromEntries(enabled.map((source) => [source.id, previous[source.id] ?? { status: "loading", apps: [], themes: [] }])));
    let alive = true;
    void Promise.all(enabled.map(async (source) => {
      try {
        const index = await fetchStoreIndex(live.request, source, controller.signal);
        if (alive) setStates((previous) => ({ ...previous, [source.id]: { status: "ready", apps: index.apps, themes: index.themes, editorial: index.editorial } }));
      } catch (failure) {
        if (alive) {
          let reason = "unavailable";
          if (failure instanceof UntrustedCertificateError) {
            reason = "certificate";
            setCertificate((current) => current ?? { host: failure.host, fingerprint: failure.fingerprint, sourceName: source.name });
          } else if (failure instanceof StoreSourceError) {
            reason = failure.code === "unavailable" && failure.status ? `http-${failure.status}` : failure.code;
          } else if (failure instanceof StoreSourceNotFoundError) {
            reason = "not-found";
          }
          setStates((previous) => ({ ...previous, [source.id]: { status: "error", apps: [], themes: [], error: reason } }));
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
  const openDetails = (entry: StoreAppEntry) => {
    if (!selectedKey) returnScroll.current = scrollSurface()?.scrollTop ?? 0;
    setSelectedKey(entryKey(entry));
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
  const rawEntries = useMemo(() => enabledSources.flatMap((source) => states[source.id]?.apps ?? []), [enabledSources, states]);
  // The same app id may be published by several sources. The catalog shows it
  // once (highest version wins); the app page lists every source.
  const allEntries = useMemo(() => {
    const groups = new Map<string, StoreAppEntry>();
    // rawEntries follows the configured source order; on equal versions the
    // first configured source stays the representative.
    for (const entry of rawEntries) {
      const current = groups.get(entry.id);
      if (!current || compareVersions(entry.version, current.version) > 0) {
        groups.set(entry.id, entry);
      }
    }
    return [...groups.values()];
  }, [rawEntries]);
  const loading = Boolean(live) && enabledSources.some((source) => !states[source.id] || states[source.id]?.status === "loading");
  const failing = enabledSources.filter((source) => states[source.id]?.status === "error");
  const deepLinkApp = useMemo(() => {
    if (!windowLocation) return null;
    try {
      const value = new URL(windowLocation, "https://shell.invalid").searchParams.get("app");
      return value && /^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$/.test(value) ? value : null;
    } catch {
      return null;
    }
  }, [windowLocation]);
  const installed = (entry: StoreAppEntry) => catalog.apps.find((app) => app.id === entry.id);
  const selected = selectedKey ? rawEntries.find((entry) => entryKey(entry) === selectedKey) ?? null : null;
  const selectedApp = selected ? installed(selected) : undefined;
  const updateFor = (appId: string): StoreUpdate | null =>
    updateState.updates.find((update) => update.appId === appId) ?? null;
  const consentJob = installJobs.find((job) => job.phase === "needs-consent" && job.consent);
  useEffect(() => {
    setUnsignedAccepted(false);
  }, [consentJob?.key]);
  const consentEntry = consentJob ? rawEntries.find((entry) => entry.id === consentJob.appId) : undefined;
  const installConsent = consentJob?.consent && consentEntry
    ? { entry: consentEntry, files: consentJob.consent.files, response: consentJob.consent.preview }
    : null;

  // A certificate problem inside a background install reuses the store's
  // trust dialog; the job itself is parked until it is resolved.
  useEffect(() => {
    const job: InstallJob | undefined = installJobs.find((item) => item.error === "certificate" && item.certificate);
    if (!job?.certificate) return;
    const sourceName = rawEntries.find((entry) => entry.id === job.appId)?.sourceName ?? job.title;
    setCertificate((current) => current ?? { ...job.certificate!, sourceName });
    dismissStoreInstall(job.key);
  }, [installJobs]);
  const selectedSource = selected ? enabledSources.find((source) => source.id === selected.sourceId) : undefined;
  const developerEntries = useMemo(() => developerKey ? allEntries.filter((entry) => publisherKey(entry) === developerKey) : [], [allEntries, developerKey]);
  const developer = developerKey && developerEntries.length ? { name: publisherLabel(developerEntries[0]!), entries: developerEntries } : null;
  const developerOrigin = developerOriginKey ? rawEntries.find((entry) => entryKey(entry) === developerOriginKey) ?? null : null;
  const developerBackLabel = developerOrigin?.title ?? t("store.allApps");
  const home = !selected && !developer && view === "discover" && sourceFilter === "all" && !query.trim() && categoryFilter === null;

  useEffect(() => {
    if (!deepLinkApp || deepLinkHandled.current || loading) return;
    const entry = allEntries.find((item) => item.id === deepLinkApp);
    if (entry) {
      deepLinkHandled.current = true;
      openDetails(entry);
    } else if (allEntries.length > 0) {
      deepLinkHandled.current = true;
      setQuery(deepLinkApp);
      setView("search");
      setSelectedKey(null);
    }
  }, [allEntries, deepLinkApp, loading]);

  useEffect(() => {
    if (selectedKey && !loading && !selected) setSelectedKey(null);
  }, [loading, selected, selectedKey]);

  const prioritizedEntries = useMemo(() => [...allEntries].sort((left, right) =>
    Number(right.featured) - Number(left.featured) ||
    (right.downloads ?? -1) - (left.downloads ?? -1) ||
    (right.rating ?? 0) - (left.rating ?? 0) ||
    left.title.localeCompare(right.title)), [allEntries]);
  const catalogEditorial = useMemo(() => {
    for (const source of enabledSources) {
      const value = states[source.id]?.editorial;
      if (value) return value;
    }
    return undefined;
  }, [enabledSources, states]);
  const allThemes = useMemo(() => enabledSources.flatMap((source) => states[source.id]?.themes ?? []), [enabledSources, states]);
  const featuredEntries = useMemo(() => {
    const picks: StoreAppEntry[] = [];
    const add = (entry: StoreAppEntry | undefined) => {
      if (!entry || picks.length >= 5 || picks.some((chosen) => entryKey(chosen) === entryKey(entry))) return;
      picks.push(entry);
    };
    for (const id of catalogEditorial?.featured ?? []) add(prioritizedEntries.find((entry) => entry.id === id));
    for (const entry of prioritizedEntries) {
      if (!entry.featured) continue;
      add(entry);
    }
    for (const entry of prioritizedEntries) add(entry);
    return picks;
  }, [catalogEditorial, prioritizedEntries]);
  const popularEntries = useMemo(() => {
    const picks: StoreAppEntry[] = [];
    const add = (entry: StoreAppEntry | undefined) => {
      if (!entry || picks.length >= 4 || picks.some((chosen) => entryKey(chosen) === entryKey(entry))) return;
      picks.push(entry);
    };
    for (const id of catalogEditorial?.popular ?? []) add(prioritizedEntries.find((entry) => entry.id === id));
    for (const entry of prioritizedEntries) add(entry);
    return picks;
  }, [catalogEditorial, prioritizedEntries]);
  const recentEntries = useMemo(() => {
    const picks: StoreAppEntry[] = [];
    const add = (entry: StoreAppEntry | undefined) => {
      if (!entry || picks.length >= 4 || picks.some((chosen) => entryKey(chosen) === entryKey(entry))) return;
      picks.push(entry);
    };
    for (const id of catalogEditorial?.recent ?? []) add(prioritizedEntries.find((entry) => entry.id === id));
    for (const entry of [...prioritizedEntries].reverse()) add(entry);
    return picks;
  }, [catalogEditorial, prioritizedEntries]);
  const homeFeatureApps = useMemo(() => {
    const picks = (catalogEditorial?.feature?.appIds ?? [])
      .map((id) => prioritizedEntries.find((entry) => entry.id === id))
      .filter((entry): entry is StoreAppEntry => Boolean(entry));
    return picks.length ? picks : featuredEntries;
  }, [catalogEditorial, featuredEntries, prioritizedEntries]);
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
  const homeCollections = useMemo<StoreEditorialCollection[]>(() => {
    const available = new Set(categoryEntries.map((group) => group.category));
    const shared = (catalogEditorial?.collections ?? []).filter((collection) => collection.category === "All Apps" || available.has(collection.category));
    if (shared.length) return shared.slice(0, 3);
    const picks: StoreEditorialCollection[] = [];
    const add = (id: string, title: string, summary: string, category: string, lead: StoreAppEntry | undefined) => {
      if (picks.length >= 3) return;
      picks.push({
        id,
        title,
        summary,
        category,
        image: lead?.screenshots[0] ?? lead?.iconUrl ?? null,
      });
    };
    for (const group of categoryEntries) add(group.category.toLocaleLowerCase().replace(/[^a-z0-9]+/g, "-"), group.category, `${group.apps.length} ${group.apps.length === 1 ? "app" : "apps"} for ${group.category.toLocaleLowerCase()}.`, group.category, group.lead);
    const lead = featuredEntries[0] ?? prioritizedEntries[0];
    add("all-apps", "The whole catalog", `${allEntries.length} signed ${allEntries.length === 1 ? "app" : "apps"} in one place.`, "All Apps", lead);
    add("new", "New and noteworthy", "Recent additions from the publishers you trust.", "All Apps", featuredEntries[1] ?? lead);
    return picks.slice(0, 3);
  }, [allEntries.length, catalogEditorial, categoryEntries, featuredEntries, prioritizedEntries]);
  const sourceEntries = useMemo(() => sourceFilter === "all" ? allEntries : allEntries.filter((entry) => entry.sourceId === sourceFilter), [allEntries, sourceFilter]);
  const categories = useMemo(() => Array.from(new Set(sourceEntries.flatMap((entry) => entry.categories))).sort((left, right) => left.localeCompare(right)), [sourceEntries]);
  const entries = useMemo(() => {
    const normalized = query.trim().toLocaleLowerCase();
    return sourceEntries
      .filter((entry) => categoryFilter === null || entry.categories.includes(categoryFilter))
      .filter((entry) => !normalized || `${entry.title} ${entry.id} ${entry.publisher} ${entry.sourceName} ${entry.categories.join(" ")}`.toLocaleLowerCase().includes(normalized))
      .sort((left, right) => left.title.localeCompare(right.title));
  }, [sourceEntries, categoryFilter, query]);
  const catalogGroups = useMemo(() => {
    const grouped = new Map<string, StoreAppEntry[]>();
    for (const entry of entries) {
      const names = entry.categories.length ? entry.categories : ["Other apps"];
      for (const category of names) {
        const list = grouped.get(category) ?? [];
        list.push(entry);
        grouped.set(category, list);
      }
    }
    return [...grouped].sort((left, right) => left[0].localeCompare(right[0]));
  }, [entries]);
  const moreFromSource = useMemo(() => selected ? rawEntries.filter((entry) => entry.sourceId === selected.sourceId && entryKey(entry) !== selectedKey) : [], [rawEntries, selected, selectedKey]);
  const selectedSources = useMemo(() => selected ? rawEntries.filter((entry) => entry.id === selected.id) : [], [rawEntries, selected]);
  const libraryEntries = useMemo(() => catalog.apps.map((app) => ({ app, entry: allEntries.find((entry) => entry.id === app.id) })).filter(({ app, entry }) => !query.trim() || `${app.title} ${app.id} ${entry?.publisher ?? ""}`.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())), [allEntries, catalog.apps, query]);
  const today = new Intl.DateTimeFormat(locale, { weekday: "long", month: "long", day: "numeric" }).format(new Date());
  const filteredSource = sourceFilter === "all" ? undefined : enabledSources.find((source) => source.id === sourceFilter);
  const filteredSourceInsecure = filteredSource ? insecureSourceUrl(filteredSource.url) : false;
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
    { id: "themes", label: t("store.themes"), icon: <SlidersIcon aria-hidden="true" /> },
    { id: "library", label: t("store.myApps"), icon: <WindowStackIcon aria-hidden="true" /> },
    { id: "search", label: t("store.searchTab"), icon: <SearchIcon aria-hidden="true" /> }
  ];
  const navigateFromIsland = (id: string) => {
    if (id === "discover") discover();
    else if (id === "all") browseAll();
    else if (id === "themes") showThemes();
    else if (id === "categories") showOverview("categories");
    else if (id === "library") showLibrary();
    else if (id === "sources") showOverview("sources");
    else if (id === "search") openSearch();
  };
  const showThemes = () => {
    setView("themes");
    setSourceFilter("all");
    setCategoryFilter(null);
    setQuery("");
    setSelectedKey(null);
    resetDeveloper();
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
  const openStoreTarget = (target: string) => {
    if (target === "featured") {
      const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches || document.querySelector('.shell')?.getAttribute("data-animations") === "off";
      document.getElementById("store-spotlight")?.scrollIntoView({ behavior: reduced ? "auto" : "smooth", block: "start" });
    } else if (target === "all" || target === "All Apps") {
      browseAll();
    } else if (categories.includes(target)) {
      selectCategory(target);
    } else {
      browseAll();
    }
  };
  const updateQuery = (value: string) => {
    setQuery(value);
    setSelectedKey(null);
    resetDeveloper();
    if (view !== "library" && view !== "search") setView("search");
  };

  const openInstalled = (app: InstalledApp) => {
    // Headless and revoked apps have no window; their management page holds
    // the runtime controls and revocation state.
    open(!app.launchable || app.revoked ? `/settings/apps/${encodeURIComponent(app.id)}` : appPath(app.id));
  };

  const installMessages = (entry: StoreAppEntry, update: boolean): InstallMessages => ({
    done: update ? t("store.updateInstalled", { title: entry.title }) : t("store.installed"),
    failed: t("store.installFailed", { title: entry.title }),
    changed: t("store.installPreviewChanged", { title: entry.title }),
    unsupported: (reason) => t("store.installPreviewUnsupported", {
      title: entry.title,
      reason: reason ?? t("store.installPreviewUnsupportedReason")
    })
  });

  // The queue lives in the shell: closing the store window (or reopening it)
  // neither aborts the download nor the install.
  const performInstall = (entry: StoreAppEntry, update = false) => {
    if (!live || installFeature.state !== "ready") return;
    setError(null);
    startStoreInstall({ request: live.request, entry, update, shareServices, messages: installMessages(entry, update) });
  };

  const confirmInstallConsent = () => {
    if (!consentJob) return;
    if (!installConsent) return;
    if (!installConsent.response.preview.signed && !unsignedAccepted) return;
    setError(null);
    confirmStoreInstall(consentJob.key, !installConsent.response.preview.signed);
  };

  const permissionLabel = (value: string): string => {
    if (value === "com.rumahl.os.network") return t("store.permissionNetwork");
    if (value === "com.rumahl.os.network.internet") return t("store.permissionNetworkInternet");
    if (value === "com.rumahl.os.network.local") return t("store.permissionNetworkLocal");
    if (value === "com.rumahl.os.settings") return t("store.permissionSettings");
    if (value === "com.rumahl.pets.interact") return t("store.permissionPets");
    if (value === "com.rumahl.os.clipboard") return t("store.permissionClipboard");
    if (value === "com.rumahl.os.apps") return t("store.permissionApps");
    if (value === "com.rumahl.os.storage") return t("store.permissionStorage");
    const tail = value.replace(/^com\.rumahl\.(os\.)?/, "").replace(/[._-]+/g, " ").trim();
    return tail ? tail.charAt(0).toUpperCase() + tail.slice(1) : value;
  };

  const previewWarning = (code: string): string => {
    switch (code) {
      case "container-network-egress": return t("store.installPreviewWarningEgress");
      case "container-network-internet": return t("store.installPreviewWarningInternet");
      case "container-network-local": return t("store.installPreviewWarningLocalNetwork");
      case "container-network-isolated": return t("store.installPreviewWarningIsolated");
      case "container-local-reachable": return t("store.installPreviewWarningLocal");
      case "container-image-unsigned": return t("store.installPreviewWarningImage");
      case "container-host-ports": return t("store.installPreviewWarningHostPorts");
      case "container-host-network": return t("store.installPreviewWarningHostNetwork");
      case "container-special-privileges": return t("store.installPreviewWarningPrivileges");
      case "always-on": return t("store.installPreviewWarningAlwaysOn");
      case "no-health-check": return t("store.installPreviewWarningNoHealth");
      case "container-settings-not-delivered": return t("store.installPreviewWarningSettings");
      case "native-unsupported": return t("store.installPreviewWarningNative");
      case "native-sandboxed": return t("store.installPreviewWarningSandboxed");
      case "native-headless": return t("store.installPreviewWarningHeadless");
      case "native-network-egress": return t("store.installPreviewWarningNativeEgress");
      case "native-network-isolated": return t("store.installPreviewWarningNativeIsolated");
      case "native-trust-disabled": return t("store.installPreviewWarningNativeTrustDisabled");
      case "native-publisher-not-allowed": return t("store.installPreviewWarningNativePublisher");
      case "native-settings-not-delivered": return t("store.installPreviewWarningNativeSettings");
      case "native-permissions-not-delivered": return t("store.installPreviewWarningNativePermissions");
      default: return t("store.installPreviewWarningGeneric");
    }
  };

  const install = (entry: StoreAppEntry, update = false) => {
    if (entry.fullAccess) {
      setFullAccess(entry);
      return;
    }
    performInstall(entry, update);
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
  const returnLabel = searching ? query.trim() ? t("store.results") : t("store.search") : query.trim() ? t("store.results") : view === "library" ? t("store.myApps") : view === "themes" ? t("store.themes") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const detailBackLabel = developer ? developer.name : returnLabel;
  const headerKicker = searching ? query.trim() ? t("store.results") : t("store.searchTab") : view === "categories" ? t("store.browse") : view === "sources" ? t("store.catalog") : selected ? t("store.catalog") : query.trim() ? t("store.results") : view === "library" ? t("store.library") : view === "themes" ? t("store.catalog") : sourceFilter !== "all" ? t("store.source") : categoryFilter ? t("store.category") : view === "all" ? t("store.catalog") : t("store.today");
  const headerTitle = searching ? query.trim() ? t("store.resultsFor", { query: query.trim() }) : t("store.search") : view === "categories" ? t("store.categories") : view === "sources" ? t("store.sources") : selected ? selected.sourceName : query.trim() ? t("store.resultsFor", { query: query.trim() }) : view === "library" ? t("store.myApps") : view === "themes" ? t("store.themes") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const headerHelp = searching ? query.trim() ? t("store.appCount", { count: entries.length }) : t("store.searchHelp") : view === "categories" ? t("store.categoriesHelp") : view === "sources" ? t("store.sourcesHelp") : selected ? selectedSourceHost ?? selected.sourceName : query.trim() ? t("store.appCount", { count: entries.length }) : view === "library" ? t("store.libraryHelp") : view === "themes" ? t("store.themesHelp") : sourceFilter !== "all" ? t("store.appCount", { count: sourceEntries.length }) : categoryFilter ? t("store.appCount", { count: entries.length }) : view === "all" ? t("store.allAppsHelp") : t("store.headlineHelp");
  const headerAside = searching ? loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : query.trim() ? "" : t("store.appCount", { count: allEntries.length }) : view === "sources" || view === "categories" ? "" : loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : view === "library" ? t("store.appCount", { count: libraryEntries.length }) : view === "themes" ? t("store.themeCount", { count: allThemes.length }) : query.trim() || sourceFilter !== "all" || categoryFilter ? "" : view === "all" ? t("store.appCount", { count: entries.length }) : today;

  const searchLabel = view === "library" ? t("store.searchInstalled") : sourceFilter !== "all" ? t("store.searchInSource", { source: sourceName }) : t("store.search");
  const topbar = <div className="store-topbar">
    <span className="store-topbar__nav-surface" aria-hidden="true" />
    <div className="store-topbar__brand">
      <span className="store-topbar__mark" aria-hidden="true"><StoreBrandMark /></span>
      <strong>{t("store.brandName")}</strong>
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
            <SidenavItem as="button" type="button" current={view === "themes"} onClick={showThemes} icon={<SlidersIcon />}>{t("store.themes")}</SidenavItem>
          </SidenavSection>
          <SidenavSection title={t("store.categories")}>
            <SidenavItem as="button" type="button" aria-current={view === "all" && sourceFilter === "all" && categoryFilter === null ? "page" : undefined} onClick={browseAll} icon={<GridIcon />}>{t("store.allApps")}</SidenavItem>
            {categories.slice(0, 6).map((category) => <SidenavItem as="button" type="button" key={category} aria-current={categoryFilter === category ? "page" : undefined} onClick={() => selectCategory(category)} icon={<StoreCategoryGlyph category={category} />}>{category}</SidenavItem>)}
            {categories.length > 6 || view === "categories" ? <SidenavItem as="button" type="button" current={view === "categories"} onClick={() => showOverview("categories")} icon={<GridIcon />}>{t("store.allCategories")}</SidenavItem> : null}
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
          {selected ? <StoreDetail entry={selected} app={selectedApp} source={selectedSource} sources={selectedSources} more={moreFromSource} update={updateFor(selected.id)} installing={installing === entryKey(selected)} busy={installing !== null || installFeature.state !== "ready"}
            backLabel={detailBackLabel} shareServices={shareServices} onShareServicesChange={setShareServices} onSource={() => selectSource(selected.sourceId)} onSelectSource={(entry) => setSelectedKey(entryKey(entry))} onBack={closeDetails} onDetails={openDetails} onDeveloper={openDeveloper} onInstall={install} onOpen={openInstalled} /> : developer ? <StoreDeveloper developer={developer.name} entries={developer.entries} backLabel={developerBackLabel} installing={installing} busy={installing !== null || installFeature.state !== "ready"} installed={installed} onBack={closeDeveloper} onDetails={openDetails} onInstall={install} onOpen={openInstalled} /> : <>
            {!home ? <header className="store-page-head">
              <div>
                <p className="store-kicker">{headerKicker}</p>
                <h1>{headerTitle}</h1>
                <p>{headerHelp}</p>
              </div>
              <div className="store-page-head__aside">
                <span>{headerAside}</span>
              </div>
            </header> : null}

            {!home && view === "all" && filteredSourceInsecure ? <p className="store-source-warning" role="status"><ShieldIcon aria-hidden="true" />{t("store.httpSourceWarning")}</p> : null}
            {!home && view === "all" ? <div className="store-browse-context">
              <Chip selected={sourceFilter === "all"} onClick={() => setSourceFilter("all")}>{t("store.allSources")}</Chip>
              {sourceFilter !== "all" ? <Chip selected onClick={() => selectSource(sourceFilter)} onRemove={() => setSourceFilter("all")} removeLabel={t("store.clearSource")}>{sourceName}</Chip> : null}
              {categoryFilter ? <Chip selected onRemove={clearCategory} removeLabel={t("store.clearCategory")}>{categoryFilter}</Chip> : null}
              <span>{t("store.appCount", { count: entries.length })}</span>
            </div> : null}

            {failing.map((source) => {
              const error = states[source.id]?.error;
              const detail = sourceErrorDetail(error);
              return <p className="store-source-error" role="status" key={source.id}>
                {t("store.sourceUnavailable", { name: source.name })}{" "}
                {t(sourceErrorKey(error), detail ? { status: detail } : {})}
              </p>;
            })}
            {error ? <p className="store-source-error" role="alert">{error}</p> : null}
            {installFeature.state !== "ready" ? <p className="store-source-error" role="status">{t("store.installUnavailable")}</p> : null}
            {view !== "library" && sources.sources.length === 0 ? <section className="store-empty"><StoreIcon aria-hidden="true" /><h2>{t("store.noSources")}</h2><p>{t("store.noSourcesHelp")}</p><Button variant="primary" onClick={() => open("/settings/store")}>{t("store.addSource")}</Button></section> : null}
            {view !== "library" && loading && allEntries.length === 0 ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div> : null}

            {view === "search" ? <div className="store-search-page">
              <div className="store-search-page__field" ref={searchFieldRef}>
                <RumahlInputGroup prefix={<SearchIcon aria-hidden="true" />} type="search" value={query} onChange={(event) => updateQuery(event.target.value)} placeholder={t("store.search")} aria-label={t("store.search")}
                  suffix={query ? <IconButton label={t("store.clearSearch")} size="xs" variant="ghost" onClick={() => updateQuery("")}>×</IconButton> : undefined} />
              </div>
              {query.trim()
                ? entries.length === 0 && !loading ? <section className="store-empty"><SearchIcon aria-hidden="true" /><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section>
                  : <div className="store-result-list">{entries.map((entry) => <StoreResultRow key={entryKey(entry)} entry={entry} app={installed(entry)} installing={installing === entryKey(entry)} busy={installing !== null || installFeature.state !== "ready"} onDetails={openDetails} onInstall={install} onOpen={openInstalled} />)}</div>
                : <section className="store-search-prompt"><span><SearchIcon aria-hidden="true" /></span><p className="store-kicker">{t("store.searchTab")}</p><h2>{t("store.exploreApps")}</h2><p>{t("store.searchPrompt")}</p></section>}
            </div> : view === "sources" ? <>
              <section className="store-panel"><h2>{t("store.howStoreWorks")}</h2><p>{t("store.sourceWorkflow")}</p></section>
              <div className="store-source-overview">{sources.sources.map((source) => <section className="store-panel" key={source.id}>
                <div className="store-panel__head"><h3>{source.name}</h3><span className="store-tag">{isDefaultStoreUrl(source.id) ? `${t("store.preinstalled")} · ` : ""}{insecureSourceUrl(source.url) ? `${t("store.insecure")} · ` : ""}{!source.enabled ? t("store.sourceDisabled") : states[source.id]?.status === "error" ? `${t("store.sourceFailed")} · ${t(sourceErrorKey(states[source.id]?.error))}` : states[source.id]?.status === "ready" ? t("store.appCount", { count: states[source.id]?.apps.length ?? 0 }) : <LoadingStatus className="loading-status--inline" label={t("store.loading")} />}</span></div>
                <p className="store-source-url">{source.url}</p>
                <div className="store-source-overview__actions"><Button size="sm" disabled={!source.enabled} onClick={() => selectSource(source.id)}>{t("store.browseSource")}</Button><Button variant="ghost" size="sm" onClick={() => open("/settings/store")}>{t("store.manageSources")}</Button></div>
              </section>)}</div>
            </> : view === "categories" ? <div className="store-web-catalog">
              {categoryEntries.map((group) => <section key={group.category} className="store-web-catalog__group" data-wide={group.apps.length > 3 ? "true" : undefined}>
                <h2 className="store-web-catalog__title"><span className="store-web-catalog__icon"><StoreCategoryGlyph category={group.category} /></span>{group.category}</h2>
                <div className="store-web-list-grid">{group.apps.map((entry) => <StoreWebListCard key={entryKey(entry)} entry={entry} onDetails={openDetails} />)}</div>
              </section>)}
            </div> : view === "themes" ? <StoreThemes themes={allThemes} onManage={() => open("/settings/display/themes")} /> : home ? <StoreDiscoverHome
              entries={prioritizedEntries}
              featured={featuredEntries}
              popular={popularEntries}
              recent={recentEntries}
              categories={categories}
              collections={homeCollections}
              themes={allThemes}
              feature={catalogEditorial?.feature ?? null}
              featureApps={homeFeatureApps}
              installing={installing}
              busy={installing !== null || installFeature.state !== "ready"}
              installed={installed}
              onDetails={openDetails}
              onInstall={install}
              onOpen={openInstalled}
              onCategory={selectCategory}
              onBrowseAll={browseAll}
              onCollections={() => showOverview("categories")}
              onManageThemes={() => open("/settings/display/themes")}
              onFeatureTarget={() => openStoreTarget(catalogEditorial?.feature?.target ?? "All Apps")}
            /> : view === "library" ? <>
              {catalog.status === "loading" ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div>
                : libraryEntries.length === 0 ? <section className="store-empty"><StoreIcon aria-hidden="true" /><h2>{query.trim() ? t("store.empty") : t("store.noInstalled")}</h2><p>{query.trim() ? t("store.emptyHelp") : t("store.noInstalledHelp")}</p><Button variant="primary" onClick={browseAll}>{t("store.allApps")}</Button></section>
                : <section className="store-grid store-library-grid">{libraryEntries.map(({ app, entry }) => {
                  const update = updateFor(app.id);
                  const auto = autoUpdateEnabledFor(updateSettings, app.id);
                  return <article className="store-grid-card store-library-card" key={app.id}>
                  <div className="store-grid-card__main">
                    <span className="store-grid-card__head">
                      <AppArtwork id={app.id} title={app.title} iconUrl={entry?.iconUrl} />
                      <span className="store-grid-card__title"><strong>{app.title}</strong><small>{entry?.sourceName ?? t("store.sourceNotInCatalog")}</small></span>
                    </span>
                    <span className="store-grid-card__summary">{entry?.summary || t("store.installedApp")}</span>
                    <span className="store-grid-card__meta">
                      <span className="store-tag">v{app.version}</span>
                      {update ? <span className="store-tag store-tag--update">{t("store.updateAvailable", { version: update.version, installed: update.installedVersion })}</span> : null}
                      {entry?.rating !== null && entry?.rating !== undefined ? <span className="store-rating">{ratingLabel(entry.rating)}</span> : null}
                    </span>
                    {entry && app.runtime === "web" ? <label className="store-auto-update" title={t("store.autoUpdateHint")}>
                      <input type="checkbox" role="switch" checked={auto} onChange={(event) => setAppAutoUpdate(app.id, event.target.checked)} aria-label={`${t("store.autoUpdate")} · ${app.title}`} />
                      <span>{t("store.autoUpdate")}</span>
                    </label> : null}
                  </div>
                  <div className="store-library-actions">
                    {entry ? <Button variant="ghost" size="sm" onClick={() => openDetails(entry)}>{t("store.details")}</Button> : null}
                    {update && entry ? <Button variant="primary" size="sm" loading={installing === entryKey(entry)} disabled={installing !== null && installing !== entryKey(entry)} onClick={() => install(entry, true)}>{installing === entryKey(entry) ? t("store.updating") : t("store.update")}</Button> : null}
                    <Button variant="secondary" size="sm" rightIcon={<ArrowIcon />} onClick={() => openInstalled(app)}>{t("store.open")}</Button>
                  </div>
                </article>;
                })}</section>}
            </> : <>
              {!query.trim() && categories.length ? <div className="store-categories" role="group" aria-label={t("store.categories")}>
                <Chip selected={categoryFilter === null} onClick={clearCategory}>{t("store.allCategories")}</Chip>
                {categories.map((category) => <Chip key={category} selected={categoryFilter === category} onClick={() => selectCategory(category)}>{category}</Chip>)}
              </div> : null}
              {entries.length === 0 && !loading ? <section className="store-empty"><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section>
                : query.trim() ? <div className="store-result-list">{entries.map((entry) => <StoreResultRow key={entryKey(entry)} entry={entry} app={installed(entry)} installing={installing === entryKey(entry)} busy={installing !== null || installFeature.state !== "ready"} onDetails={openDetails} onInstall={install} onOpen={openInstalled} />)}</div>
                : <>
                  <div className="store-web-catalog">
                    {catalogGroups.map(([category, apps]) => <section key={category} className="store-web-catalog__group" data-wide={apps.length > 3 ? "true" : undefined}>
                      <h2 className="store-web-catalog__title"><span className="store-web-catalog__icon"><StoreCategoryGlyph category={category} /></span>{category}</h2>
                      <div className="store-web-list-grid">{apps.map((entry) => <StoreWebListCard key={entryKey(entry)} entry={entry} onDetails={openDetails} />)}</div>
                    </section>)}
                  </div>
                </>}
            </>}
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
      {fullAccess ? <RumahlModal open kind="alert" onClose={() => setFullAccess(null)} title={t("store.fullAccessTitle")} description={t("store.fullAccessWarning", { title: fullAccess.title })} application={t("store.brandName")} closeLabel={t("store.fullAccessCancel")}>
        <div className="store-full-access">
          <p className="store-full-access__liability">{t("store.fullAccessLiability")}</p>
          <div className="store-certificate__actions">
            <Button variant="secondary" onClick={() => setFullAccess(null)}>{t("store.fullAccessCancel")}</Button>
            <Button variant="danger" onClick={() => { if (!fullAccess) return; const entry = fullAccess; setFullAccess(null); void performInstall(entry); }}>{t("store.fullAccessAccept")}</Button>
          </div>
        </div>
      </RumahlModal> : null}
      {installConsent ? <RumahlModal open kind="alert" onClose={() => { if (consentJob) dismissStoreInstall(consentJob.key); }} title={t("store.installPreviewTitle", { title: installConsent.entry.title })} description={t("store.installPreviewHelp")} application={t("store.brandName")} closeLabel={t("store.installPreviewCancel")}>
        <div className="store-install-preview">
          <dl className="store-certificate__facts">
            <div><dt>{t("store.installPreviewRuntime")}</dt><dd>{installConsent.response.preview.runtime === "container" ? t("store.installPreviewRuntimeContainer") : installConsent.response.preview.runtime === "native" ? t("store.installPreviewRuntimeNative") : t("store.installPreviewRuntimeWeb")}</dd></div>
            <div><dt>{t("store.installPreviewPublisher")}</dt><dd>{installConsent.response.preview.publisherId}</dd></div>
            <div><dt>{t("store.installPreviewSigningKey")}</dt><dd>{installConsent.response.preview.signed
              ? <code>{installConsent.response.preview.signingKeyId}</code>
              : <strong className="store-unsigned">{t("store.installPreviewUnsigned")}</strong>}</dd></div>
            <div><dt>{t("store.installPreviewManifest")}</dt><dd><code>{installConsent.response.preview.manifestSha256}</code></dd></div>
            <div><dt>{t("store.installPreviewFiles")}</dt><dd>{t("store.installPreviewFileCount", { count: installConsent.response.preview.fileCount, size: formatBytes(installConsent.response.preview.totalBytes) })}</dd></div>
            <div><dt>{t("store.installPreviewLifecycle")}</dt><dd>{installConsent.response.preview.lifecycle === "always-on" ? t("store.installPreviewLifecycleAlwaysOn") : t("store.installPreviewLifecycleOnDemand")}</dd></div>
            {installConsent.response.preview.container ? <>
              <div><dt>{t("store.installPreviewImage")}</dt><dd><code>{installConsent.response.preview.container.artifactPath}</code> · {formatBytes(installConsent.response.preview.container.artifactBytes)} <code>{installConsent.response.preview.container.artifactSha256}</code></dd></div>
              <div><dt>{t("store.installPreviewEndpoint")}</dt><dd>{installConsent.response.preview.container.endpoint ? `${installConsent.response.preview.container.endpoint.protocol} · ${t("store.installPreviewEndpointPort", { port: installConsent.response.preview.container.endpoint.port, path: installConsent.response.preview.container.endpoint.path })}` : t("store.installPreviewNoEndpoint")}</dd></div>
              <div><dt>{t("store.installPreviewHealth")}</dt><dd>{installConsent.response.preview.container.endpoint?.health ?? t("store.installPreviewNoHealth")}</dd></div>
            </> : null}
            {installConsent.response.preview.native ? <>
              <div><dt>{t("store.installPreviewArtifact")}</dt><dd><code>{installConsent.response.preview.native.artifactPath}</code> · {formatBytes(installConsent.response.preview.native.artifactBytes)} <code>{installConsent.response.preview.native.artifactSha256}</code></dd></div>
              <div><dt>{t("store.installPreviewAbi")}</dt><dd><code>{installConsent.response.preview.native.abi}</code></dd></div>
            </> : null}
          </dl>
          <div className="store-install-preview__section">
            <strong>{t("store.installPreviewPermissions")}</strong>
            {installConsent.response.preview.permissions.length
              ? <ul>{installConsent.response.preview.permissions.map((permission) => <li key={permission.permission}><span title={permission.permission}>{permissionLabel(permission.permission)}</span> · {permission.scope}{permission.required ? ` · ${t("store.installPreviewRequired")}` : ""}{permission.reason ? ` — ${permission.reason}` : ""}</li>)}</ul>
              : <p>{t("store.installPreviewNoPermissions")}</p>}
          </div>
          {installConsent.response.preview.settings.length ? <div className="store-install-preview__section">
            <strong>{t("store.installPreviewSettings")}</strong>
            <p>{t("store.installPreviewSettingsCount", { count: installConsent.response.preview.settings.length })}{installConsent.response.preview.settings.some((setting) => setting.kind === "secret") ? ` · ${t("store.installPreviewSettingsSecrets")}` : ""}</p>
          </div> : null}
          {installConsent.response.preview.warnings.length ? <div className="store-install-preview__section store-install-preview__warnings">
            <strong>{t("store.installPreviewWarnings")}</strong>
            <ul>{installConsent.response.preview.warnings.map((warning) => <li key={warning}>{previewWarning(warning)}</li>)}</ul>
          </div> : null}
          {installConsent.response.preview.signed ? null : <div className="store-install-preview__section store-install-preview__warnings">
            <strong>{t("store.installPreviewUnsigned")}</strong>
            <p>{t("store.installPreviewUnsignedHelp")}</p>
            <label className="store-unsigned-consent">
              <input type="checkbox" checked={unsignedAccepted} onChange={(event) => setUnsignedAccepted(event.target.checked)} />
              <span>{t("store.installPreviewUnsignedAccept")}</span>
            </label>
          </div>}
          {installConsent.response.preview.runtime === "container" ? <p className="store-full-access__liability">{t("store.installPreviewLiability")}</p> : null}
          {installConsent.response.preview.runtime === "native" ? <p className="store-full-access__liability">{t("store.installPreviewNativeLiability")}</p> : null}
          <div className="store-certificate__actions">
            <Button variant="secondary" onClick={() => { if (consentJob) dismissStoreInstall(consentJob.key); }}>{t("store.installPreviewCancel")}</Button>
            <Button variant="primary" disabled={!installConsent.response.preview.installable || (!installConsent.response.preview.signed && !unsignedAccepted)} onClick={confirmInstallConsent}>{t("store.installPreviewConfirm")}</Button>
          </div>
        </div>
      </RumahlModal> : null}
    </main>
  </>;
}
