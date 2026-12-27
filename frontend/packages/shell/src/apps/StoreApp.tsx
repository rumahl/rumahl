import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AppNavLayout, Button, GroupContainer, GroupRow, IconButton, List, ListItem, RumahlInputGroup, RumahlModal, RumahlSearchField, SidenavItem, SidenavSection, type MobileIslandNavItem } from "@rumahl/ui/components";
import { LoadingStatus } from "../components/LoadingStatus";
import { MobileNavBar } from "../components/MobileNavBar";
import { ArrowIcon, ArrowLeftIcon, CheckIcon, DocumentIcon, GridIcon, RefreshIcon, SearchIcon, SettingsIcon, ShieldIcon, SparkIcon, StoreIcon, WindowStackIcon } from "../icons";
import { useAppTopbarHost } from "../components/ProtectedWindow";
import { useElementWidth } from "../components/useElementWidth";
import { AppIcon } from "./AppTile";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { APP_ID, appPath } from "../routing/paths";
import { useWindowLocation } from "../routing/window-location";
import { useAppCatalog, CATALOG_REFRESH_EVENT, rememberStoreAppIcon, storeAppIconSrc, useStoreAppIcons } from "./AppCatalog";
import { browserProfile } from "../preferences/storage";
import { useThemeTuning } from "../preferences/theme-tuning";
import { AppActionError, appOperationActionLabel, fetchAppDependents, formatAppActionError, importPackage, isTechnicalDetail, operationStageLabel, operationStatusLabel, SystemComponentRequiredError, uninstallApp, type AppDependency, type AppOperation, type InstalledApp } from "./client";
import { CustomPackageError, readCustomPackageZip, type CustomPackageZip } from "./customPackage";
import { useFeature } from "../features/ShellFeatures";
import { OFFICIAL_STORE_INDEX_URL, fetchStoreAppDetail, fetchStoreIndex, formatCertificateFingerprint, isLocalDeveloperStore, storeImageUrl, storeSourceKind, trustStoreCertificate, UntrustedCertificateError, useStoreSources, type StoreAppEntry, type StoreAppRelease, type StoreAppRequirement, type StoreEditorial, type StoreEditorialCollection, type StoreEditorialFeature, type StoreSource, type StoreThemeEntry } from "../store/sources";
import { searchStoreApps } from "../store/search";
import { LINUX_RUNTIME_ALPHA_APPS, LINUX_RUNTIME_ALPHA_SOURCE } from "../store/linux-runtime-alpha";
import { previewMatches } from "../store/preview";
import { SourceKindTag } from "../store/SourceKindTag";
import { isUnverifiedSystemEntry } from "../store/system";
import { showToast } from "../shell/toasts";
import { CategoryGlyph, categoryTone } from "./store-art";
import { installStorePackage, packageInstallLabel, type PackageInstallStatus } from "./install-status";
import { PackageInstallProgress } from "./PackageInstallProgress";
import { AppIconImage } from "./AppIconImage";
import { AiBadge, AppInfoBox } from "./AppDetails";
import { firstPartyAppDetails } from "./first-party-details";
import { MarkdownDocument } from "./editor/markdown";
import { permissionDescription, permissionLabel } from "./permissions";

interface SourceState {
  status: "loading" | "ready" | "error";
  apps: readonly StoreAppEntry[];
  themes: readonly StoreThemeEntry[];
  editorial: StoreEditorial | null;
}

type StoreView = "discover" | "all" | "library" | "activity" | "categories" | "sources" | "search";

const entryKey = (entry: StoreAppEntry) => `${entry.sourceId}:${entry.id}`;

/** Reserved capabilities that resolve to a Store listing by convention. */
const CAPABILITY_COMPONENTS: Readonly<Record<string, string>> = {
  "com.rumahl.streaming.v1": "com.rumahl.streaming"
};

function requirementAppId(requirement: StoreAppRequirement): string | undefined {
  return requirement.appId ?? (requirement.capability ? CAPABILITY_COMPONENTS[requirement.capability] : undefined);
}

type ServiceRole = "app" | "database" | "cache" | "worker" | "ml" | "service";

function serviceRole(service: { id: string; image: string; kind?: string | undefined }): ServiceRole {
  const id = service.id.toLocaleLowerCase();
  const image = service.image.toLocaleLowerCase();
  if (id === "main" || id === "app") return "app";
  if (id.includes("database") || id === "db" || image.includes("postgres") || image.includes("mysql") || image.includes("mariadb")) return "database";
  if (id.includes("cache") || id.includes("redis") || id.includes("valkey") || image.includes("redis") || image.includes("valkey")) return "cache";
  if (id.includes("worker")) return "worker";
  if (id.includes("machine") || id.includes("ml") || id.includes("inference")) return "ml";
  return "service";
}

function serviceRepository(image: string): string {
  return image.split("@")[0] ?? image;
}

function serviceName(id: string, kind: string | undefined, title: string): string {
  if (id === "main" || id === "app") return title;
  const value = (kind ?? id).replace(/[._-]+/g, " ").trim();
  return value.replace(/\b\w/g, (letter) => letter.toLocaleUpperCase()) || id;
}

function ContainerGlyph() {
  return <svg viewBox="0 0 24 24" width="21" height="21" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3.5 7.5h17v11a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-11Z" />
    <path d="M3.5 7.5 6 4h12l2.5 3.5M8 12h8M8 16h5" />
  </svg>;
}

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

function AppArtwork({ id, title, iconUrl, large = false }: { id: string; title: string; iconUrl?: string | null | undefined; large?: boolean }) {
  const storeIcons = useStoreAppIcons();
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const cached = storeAppIconSrc(storeIcons, id);
  const candidates = [iconUrl ? storeImageUrl(iconUrl) : null, cached].filter((value, index, list): value is string =>
    Boolean(value) && list.indexOf(value) === index);
  const src = candidates.find((candidate) => candidate !== failedSrc) ?? null;
  const initial = title.trim().slice(0, 1).toLocaleUpperCase() || "·";
  return <span className={`store-art${large ? " store-art--large" : ""}`} data-app={id} data-app-icon aria-hidden="true">
    {src
      ? <AppIconImage key={src} src={src} loading="lazy" onError={() => setFailedSrc(src)} />
      : <span className="store-art__glyph">{initial}</span>}
  </span>;
}

function StoreInstallRing() {
  return <svg className="store-install-ring store-install-ring--busy" viewBox="0 0 64 64" aria-hidden="true">
    <circle className="store-install-ring__track" cx="32" cy="32" r="29" />
    <circle className="store-install-ring__value" cx="32" cy="32" r="29" strokeDasharray="42 141" />
  </svg>;
}

interface StoreInstallingItem {
  key: string;
  appId: string | null;
  title: string;
  iconUrl: string | null;
  status: PackageInstallStatus;
  entry?: StoreAppEntry | undefined;
}

function StoreInstallingApps({ items, onDetails }: { items: readonly StoreInstallingItem[]; onDetails: (entry: StoreAppEntry) => void }) {
  const { t } = useI18n();
  if (items.length === 0) return null;
  return <section className="store-installing" aria-label={t("store.installingApps")}>
    <header className="store-installing__head">
      <h2>{t("store.installingApps")}</h2>
      <span className="store-installing__count">{t("store.installingAppsCount", { count: items.length })}</span>
    </header>
    <GroupContainer>
      <List className="store-installing__list">
        {items.map((item) => <ListItem key={item.key} className="store-installation-row"
          title={item.title}
          leading={<AppArtwork id={item.appId ?? "app"} title={item.title} iconUrl={item.iconUrl} />}
          trailing={item.entry ? <Button variant="ghost" size="sm" onClick={() => { if (item.entry) onDetails(item.entry); }}>{t("store.installOpenDetails")}</Button> : undefined}>
          <PackageInstallProgress status={item.status} appId={item.appId} />
        </ListItem>)}
      </List>
    </GroupContainer>
  </section>;
}

function StoreInstallLog({ operations, entries, onDetails }: {
  operations: readonly AppOperation[];
  entries: readonly StoreAppEntry[];
  onDetails: (entry: StoreAppEntry) => void;
}) {
  const { t, locale } = useI18n();
  const formatTime = (seconds: number) => {
    try {
      return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(new Date(seconds * 1000));
    } catch {
      return "";
    }
  };
  const [filter, setFilter] = useState<"all" | "succeeded" | "failed">("all");
  const history = operations.filter((operation) => operation.state !== "running");
  const visible = history.filter((operation) => filter === "all" || operation.state === filter);
  if (history.length === 0) {
    return <section className="store-empty store-install-log-empty">
      <span className="store-empty__logo" aria-hidden="true"><DocumentIcon /></span>
      <h2>{t("store.installLogEmpty")}</h2>
      <p>{t("store.installLogEmptyHelp")}</p>
    </section>;
  }
  return <section className="store-install-log" aria-label={t("store.installHistory")}>
    <header className="store-install-log__toolbar">
      <h2>{t("store.installHistory")}</h2>
      <div className="store-install-log__filters" role="group" aria-label={t("store.installHistory")}>
        {(["all", "succeeded", "failed"] as const).map((value) => <Button key={value} size="sm"
          variant={filter === value ? "secondary" : "ghost"} aria-pressed={filter === value} onClick={() => setFilter(value)}>
          {t(value === "all" ? "store.installFilterAll" : value === "succeeded" ? "apps.status.completed" : "apps.status.failed")}
        </Button>)}
      </div>
    </header>
    {visible.length === 0 ? <p className="store-operation-status">{t("store.installHistoryNoMatch")}</p> : null}
    {visible.map((operation) => {
      const entry = operation.appId ? entries.find((candidate) => candidate.id === operation.appId) : undefined;
      const title = operation.title?.trim() || entry?.title || operation.appId || t("store.installLogUnknownApp");
      const status = operation.state === "failed"
        ? t("apps.status.failed")
        : operation.state === "succeeded"
          ? t("apps.status.completed")
          : operationStatusLabel(t, operation.stage, operation.action);
      const errorText = operation.error
        ? formatAppActionError(t, new AppActionError(operation.error.code, operation.error.detail, operation.error.retryable))
        : null;
      return <article key={operation.operationId} className="store-install-log__item" data-state={operation.state}>
        <header className="store-install-log__head">
          {entry
            ? <button type="button" className="store-install-log__identity" onClick={() => onDetails(entry)}>
                <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
                <span><strong>{title}</strong><small>{appOperationActionLabel(t, operation.action)} · {formatTime(operation.startedAt)}</small></span>
              </button>
            : <span className="store-install-log__identity">
                <AppArtwork id={operation.appId ?? "app"} title={title} iconUrl={null} />
                <span><strong>{title}</strong><small>{appOperationActionLabel(t, operation.action)} · {formatTime(operation.startedAt)}</small></span>
              </span>}
          <span className="store-install-log__status" data-state={operation.state}>{status}</span>
        </header>
        {errorText ? <p className="store-install-log__error" role="alert">{errorText}</p> : null}
        <details className="store-install-log__steps">
          <summary>{t("store.installLogDetails")}</summary>
          {operation.log.length === 0
            ? <p className="store-install-log__no-steps">{operationStageLabel(t, operation.stage)}</p>
            : <ol>{operation.log.map((step, stepIndex) => <li key={`${operation.operationId}:${stepIndex}`}>
                <time>{formatTime(step.at)}</time>
                <span className="store-install-log__stage">{operationStageLabel(t, step.stage)}</span>
                {step.detail ? <small>{step.detail}</small> : null}
              </li>)}</ol>}
        </details>
      </article>;
    })}
  </section>;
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

/** Merge trusted native metadata (for example AI provenance) into a listing. */
function withFirstPartyDetails(entry: StoreAppEntry): StoreAppEntry {
  const details = firstPartyAppDetails(entry.id);
  if (!details) return entry;
  return {
    ...entry,
    ...(details.ai ? { ai: true } : {}),
    ...(entry.infoBox || !details.infoBox ? {} : { infoBox: details.infoBox }),
  };
}

function StoreAction({ entry, app, installing, busy, onInstall, onOpen, onUninstall, compact = false }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
  onUninstall?: ((app: InstalledApp) => void) | undefined;
  compact?: boolean;
}) {
  const { t } = useI18n();
  const { live } = useShell();
  const demo = Boolean(live?.demo);
  const size = compact ? "sm" : "md";
  const variant = compact ? "secondary" : "primary";
  const update = app ? isNewerVersion(entry.version, app.version) : false;
  const system = app?.system ?? entry.system;
  if (installing) {
    return <Button variant={variant} size={size} disabled>
      {t(app ? "apps.status.updating" : "store.installing")}
    </Button>;
  }
  if (app) {
    return <span className="store-actions">
      {update && !demo ? <Button variant={variant} size={size} disabled={busy} onClick={() => onInstall(entry)}>{t("store.update")}</Button> : null}
      <Button variant={variant} size={size} disabled={busy || Boolean(system)} title={system ? t("store.systemOpenUnavailable") : undefined} onClick={() => onOpen(app)}>{t(app.launchable ? "store.open" : "settings.appManage")}</Button>
      {onUninstall && !demo ? <Button variant="danger" size={size} disabled={busy} onClick={() => onUninstall(app)}>{t("store.uninstall")}</Button> : null}
    </span>;
  }
  if (demo) return <span className="store-demo-action">{t("store.demoOnly")}</span>;
  return <Button variant={variant} size={size} disabled={busy} onClick={() => onInstall(entry)}>{t("store.install")}</Button>;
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

function StoreGridCard({ entry, app, installing, busy, onDetails, onInstall, onOpen, onUninstall }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  installing: boolean;
  busy: boolean;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
  onUninstall?: ((app: InstalledApp) => void) | undefined;
}) {
  const { t, locale } = useI18n();
  const catalog = useAppCatalog();
  const active = installing
    ? catalog.operations.find((operation) => operation.appId === entry.id && (operation.action === "install" || operation.action === "update"))
    : undefined;
  const installStage = active?.stage ?? "queued";
  const installLabel = installing ? operationStatusLabel(t, installStage, active?.action ?? "install") : null;
  return <article className="store-grid-card" data-installing={installing || undefined}>
    <button type="button" className="store-grid-card__media" onClick={() => onDetails(entry)} aria-label={entry.title}>
      <StoreShot entry={entry} className="store-grid-card__shot" alt={entry.title} />
    </button>
    <div className="store-grid-card__body">
      <div className="store-grid-card__head">
        <button type="button" className="store-grid-card__identity" onClick={() => onDetails(entry)}>
          <span className={`store-grid-card__art${installing ? " is-installing" : ""}`}>
            <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
            {installing ? <>
              <StoreInstallRing />
              <span className="store-grid-card__install-status" role="status">{installLabel}</span>
            </> : null}
          </span>
          <span className="store-grid-card__title"><strong>{entry.title}</strong><small>{entry.sourceName}</small></span>
        </button>
        <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} onUninstall={onUninstall} compact />
      </div>
      <p className="store-grid-card__summary">{entry.summary || t("store.noDescription")}</p>
      <div className="store-grid-card__meta">
        {entry.ai ? <AiBadge compact /> : null}
        {entry.rating !== null ? <span className="store-rating">{ratingLabel(entry.rating)}</span> : null}
        {entry.downloads !== null ? <span>{downloadsLabel(locale, entry.downloads)}</span> : null}
        {entry.categories[0] ? <span className="store-tag">{entry.categories[0]}</span> : null}
        {entry.system ? <span className="store-pill store-pill--system">{t(entry.system === "service" ? "store.systemService" : "store.systemApp")}</span> : null}
        {isUnverifiedSystemEntry(entry) ? <span className="store-pill store-pill--warning">{t("store.unsigned")}</span> : null}
        {app ? <span className="store-pill store-pill--installed">{t("store.installedShort")}</span> : null}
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

function StoreDeveloper({ developer, entries, backLabel, installing, busy, installed, error, progress, onBack, onDetails, onInstall, onOpen, onUninstall }: {
  developer: string;
  entries: readonly StoreAppEntry[];
  backLabel: string;
  installing: string | null;
  busy: boolean;
  installed: (entry: StoreAppEntry) => InstalledApp | undefined;
  error?: string | null | undefined;
  progress?: string | null | undefined;
  onBack: () => void;
  onDetails: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry) => void;
  onOpen: (app: InstalledApp) => void;
  onUninstall?: ((app: InstalledApp) => void) | undefined;
}) {
  const { t } = useI18n();
  const lead = entries.find((entry) => entry.screenshots.length > 0);
  const preview = lead?.screenshots[0];
  const sourceCount = new Set(entries.map((entry) => entry.sourceName)).size;
  return <div className="store-web store-developer-page">
    <div className="store-discover-stage store-developer-stage" data-tone={categoryTone(lead?.categories[0])}>
      {preview ? <div className="store-stage-wash" aria-hidden="true"><img src={storeImageUrl(preview)} alt="" /></div> : null}
      <div>
        <Button variant="ghost" size="sm" leftIcon={<ArrowLeftIcon />} onClick={onBack}>{t("store.backTo", { place: backLabel })}</Button>
      </div>
      <header className="store-discover-head">
        <h1>{developer}</h1>
        <p>{t("store.appCount", { count: entries.length })} · {t("store.sourceCount", { count: sourceCount })}</p>
      </header>
    </div>

    <section className="store-section">
      <StoreSectionHead title={t("store.appsByDeveloper", { developer })} />
      {error ? <p className="store-source-error" role="alert">{error}</p> : null}
      {progress ? <p className="store-operation-status" role="status">{progress}</p> : null}
      <div className="store-grid store-developer-grid">
        {entries.map((entry) => <StoreGridCard key={entryKey(entry)} entry={entry} app={installed(entry)} installing={installing === entryKey(entry)} busy={busy} onDetails={onDetails} onInstall={onInstall} onOpen={onOpen} onUninstall={onUninstall} />)}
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
  const detail = id === "com.rumahl.os.background"
    ? {
        title: "Run in the background",
        summary: "The app may keep running after its last window closes so background sync and notifications can continue.",
        can: ["Finish sync, uploads and background events while no window is open.", "Reopen quickly with its state intact."],
        cannot: ["Show a window or capture the screen while it runs in the background.", "Continue after the task or the permission is revoked."]
      }
    : known
    ? NETWORK_PERMISSION[runtime === "native" ? "native" : runtime === "web" ? "web" : "container"]
    : {
        title: permissionLabel(t, id),
        summary: permissionDescription(t, id) || t("store.permissionsHelp"),
        can: [] as string[],
        cannot: [] as string[]
      };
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

function StoreDetail({ entry, app, source, more, catalog, installing, busy, backLabel, initialVersion, error, installState, onSource, onBack, onBrowseAll, onCategory, onDetails, onDeveloper, onInstall, onOpen, onUninstall }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  source: StoreSource | undefined;
  more: readonly StoreAppEntry[];
  catalog: readonly StoreAppEntry[];
  installing: boolean;
  busy: boolean;
  backLabel: string;
  initialVersion?: string | null;
  error?: string | null | undefined;
  installState?: PackageInstallStatus | null | undefined;
  onSource: () => void;
  onBack: () => void;
  onBrowseAll: () => void;
  onCategory: (category: string) => void;
  onDetails: (entry: StoreAppEntry) => void;
  onDeveloper: (entry: StoreAppEntry) => void;
  onInstall: (entry: StoreAppEntry, release?: StoreAppRelease) => void;
  onOpen: (app: InstalledApp) => void;
  onUninstall?: ((app: InstalledApp) => void) | undefined;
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
  const [versionLineFilter, setVersionLineFilter] = useState("all");
  const [versionKindFilter, setVersionKindFilter] = useState<"all" | "security" | "affected" | "current">("all");
  const shotOpener = useRef<HTMLButtonElement | null>(null);
  const shotsTrack = useRef<HTMLDivElement | null>(null);
  useEffect(() => {
    setShotIndex(null);
    setShotSlide(0);
    setVersionsOpen(false);
    setVersionQuery("");
    setVersionLineFilter("all");
    setVersionKindFilter("all");
  }, [entry]);
  const closeShot = () => {
    setShotIndex(null);
    requestAnimationFrame(() => shotOpener.current?.focus());
  };
  const wash = entry.screenshots[0] ? storeImageUrl(entry.screenshots[0]) : entry.iconUrl ? storeImageUrl(entry.iconUrl) : null;
  const versionId = useId();
  const runtimeLabel = entry.system === "service"
    ? t("store.systemService")
    : entry.runtime === "container"
      ? t("store.runtimeContainer")
      : entry.runtime === "upstream" || entry.distribution
        ? t("store.runtimeLinuxRuntimeApp")
        : entry.runtime === "runtime"
          ? t("store.runtimeLinuxRuntime")
          : entry.runtime === "native"
            ? entry.system === "app" ? t("store.systemApp") : t("store.runtimeNative")
            : entry.runtime === "web"
              ? t("store.runtimeWeb")
              : t("store.runsLocally");
  const distributionLabel = entry.distribution?.type === "bundled"
    ? t("store.distributionBundled")
    : entry.distribution?.type === "upstream"
      ? t("store.distributionUpstream")
      : entry.distribution?.type === "external"
        ? t("store.distributionExternal")
        : null;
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
  const versionLine = (version: string) => {
    const parts = version.replace(/^v/i, "").split(/[.+-]/);
    const major = Number.parseInt(parts[0] ?? "0", 10) || 0;
    if (parts.length >= 2 && major >= 2000) {
      return `${major}.${Number.parseInt(parts[1] ?? "0", 10) || 0}`;
    }
    return String(major);
  };
  const currentRelease: StoreAppRelease = entry.versionHistory.find((release) => release.version === entry.version) ?? {
    version: entry.version,
    releaseNotes: entry.releaseNotes ?? "",
    ...(entry.packageUrl ? { packageUrl: entry.packageUrl } : {}),
    ...(entry.signed !== undefined ? { signed: entry.signed } : {})
  };
  const releases: StoreAppRelease[] = [
    currentRelease,
    ...entry.versionHistory.filter((release) => release.version !== entry.version)
  ];
  const newestFirst = [...releases].sort((left, right) =>
    (right.publishedAt ? Date.parse(right.publishedAt) : 0) -
    (left.publishedAt ? Date.parse(left.publishedAt) : 0));
  const maintainedLines = (entry.releaseLines ?? []).filter((line) => line.maintained !== false);
  const showReleaseLines = maintainedLines.length > 1 ||
    maintainedLines.some((line) => line.channel !== "stable" || line.status !== "active");
  const lineLabels = new Map((entry.releaseLines ?? []).map((line) => [line.id, line.label]));
  const lineStatuses = new Map((entry.releaseLines ?? []).map((line) => [line.id, line.status]));
  const lineHeads = new Map((entry.releaseLines ?? []).map((line) => [line.id, line.version]));
  const lineCounts = new Map<string, number>();
  for (const release of releases) {
    const line = release.line || versionLine(release.version);
    lineCounts.set(line, (lineCounts.get(line) ?? 0) + 1);
  }
  const lineOptions = [...lineCounts.entries()]
    .sort(([left], [right]) => right.localeCompare(left, "en", { numeric: true }))
    .map(([id, count]) => ({
      id,
      label: lineLabels.get(id) ?? (id.includes(".") ? id : `${id}.x`),
      count
    }));
  const versionNeedle = versionQuery.trim().toLocaleLowerCase();
  const filteredReleases = newestFirst.filter((release) => {
    const line = release.line || versionLine(release.version);
    if (versionLineFilter !== "all" && line !== versionLineFilter) return false;
    if (versionKindFilter === "security" && !release.security) return false;
    if (versionKindFilter === "affected" && !release.vulnerable) return false;
    if (versionKindFilter === "current" && release.version !== entry.version) return false;
    if (!versionNeedle) return true;
    const haystack = `${release.version} ${line} ${release.channel ?? ""} ${release.security?.advisory ?? ""} ${release.security?.summary ?? ""} ${release.releaseNotes}`.toLocaleLowerCase();
    return haystack.includes(versionNeedle);
  });
  const versionRow = (release: StoreAppRelease) => {
    const line = release.line || versionLine(release.version);
    const status = lineStatuses.get(line);
    const current = release.version === entry.version;
    return <li key={`${release.version}:${release.line ?? ""}:${release.channel ?? ""}`} data-requested={initialVersion === release.version ? "true" : undefined}>
      <div className="store-version-list__head">
        <strong>v{release.version}</strong>
        {current
          ? <span className="store-version-list__status" data-status="current">{t("store.versionCurrent")}</span>
          : status === "eol" || status === "deprecated"
            ? <span className="store-version-list__status" data-status="eol">{t("store.releaseLineEol")}</span>
            : lineHeads.get(line) === release.version
              ? <span className="store-version-list__status" data-status="maintained">{t("store.releaseLineMaintained")}</span>
              : <span className="store-version-list__status" data-status="older">{t("store.releaseLineOlder")}</span>}
        {release.line && (showReleaseLines || (release.channel && release.channel !== "stable"))
          ? <span className="store-version-list__line">{release.channel && release.channel !== "stable" ? `${release.channel} · ` : ""}{release.line}</span>
          : null}
        {release.security
          ? <span className="store-version-list__security" data-severity={release.security.severity ?? "medium"} title={release.security.advisory ? t("store.versionAdvisoryNamed", { advisory: release.security.advisory }) : t("store.versionSecurity")}>{t("store.versionSecurity")}</span>
          : null}
        {release.vulnerable ? <span className="store-version-list__vulnerable" title={t("store.versionAffectedHelp")}>{t("store.versionAffected")}</span> : null}
        {release.publishedAt ? <time dateTime={release.publishedAt}>{releaseDate.format(new Date(release.publishedAt))}</time> : null}
      </div>
      {release.security?.summary || release.security?.advisory
        ? <p className="store-version-list__security-note">
            {release.security.summary}
            {release.security.summary && release.security.advisory ? " " : null}
            {release.security.advisory ? <code>{release.security.advisory}</code> : null}
          </p>
        : null}
      {release.releaseNotes
        ? <details className="store-version-list__notes" open={current}>
            <summary>{t("store.releaseNotes")}</summary>
            <MarkdownDocument source={release.releaseNotes} className="store-markdown store-markdown--compact" />
          </details>
        : <p>{t("store.versionNoNotes")}</p>}
      {release.advisories?.length ? <div className="store-version-list__advisories">
        {release.advisories.map((advisory) => <p className="store-version-list__advisory" key={advisory.id}>
          <span data-severity={advisory.severity ?? "medium"}>{advisory.severity ?? t("store.versionAdvisory")}</span>{" "}
          <code>{advisory.id}</code>
          {advisory.summary ? <> · {advisory.summary}</> : null}
          {advisory.fixed ? <> · {t("store.versionAdvisoryFixed", { version: advisory.fixed })}</> : <> · {t("store.versionNoFixYet")}</>}
          {advisory.url ? <> · <a href={advisory.url} target="_blank" rel="noreferrer">{t("store.versionAdvisoryLink")} ↗</a></> : null}
        </p>)}
      </div> : null}
      {release.releaseNotesUrl ? <a className="store-version-list__notes-link" href={release.releaseNotesUrl} target="_blank" rel="noreferrer">{t("store.releaseNotesFull")} ↗</a> : null}
      <div className="store-version-list__actions">
        {demo
          ? <span>{t("store.demoOnly")}</span>
          : <>
            {release.packageUrl ? <a href={release.packageUrl} target="_blank" rel="noreferrer">{t("store.versionDownload")}</a> : <span>{t("store.versionUnavailable")}</span>}
            <Button variant="secondary" size="sm" disabled={!release.packageUrl || busy} onClick={() => onInstall(entry, release)}>{t("store.versionInstall", { version: release.version })}</Button>
          </>}
      </div>
    </li>;
  };
  const technicalDetails: { label: string; values: readonly string[] }[] = [];
  if (entry.systemRequirements?.length) technicalDetails.push({ label: t("store.systemRequirements"), values: entry.systemRequirements });
  if (entry.supportedArchitectures?.length) technicalDetails.push({ label: t("store.supportedArchitectures"), values: entry.supportedArchitectures });
  if (entry.dependencies?.length) technicalDetails.push({ label: t("store.dependencies"), values: entry.dependencies });
  if (entry.license) technicalDetails.push({ label: t("store.license"), values: [entry.license] });
  if (entry.integrations?.length) technicalDetails.push({ label: t("store.integrations"), values: entry.integrations });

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
          <span className="store-app-head__art" aria-hidden="true">
            <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
          </span>
          <div className="store-app-head__copy">
            <div className="store-app-head__eyebrow">
              {entry.system ? <><ShieldIcon aria-hidden="true" /><span>{t(entry.system === "service" ? "store.systemService" : "store.systemApp")}</span><span>·</span></> : <>
                <span>{entry.categories[0] ?? t("store.category")}</span>
                <span>·</span>
              </>}
              {entry.alpha
                ? <span>{t("store.alphaBadge")}</span>
                : entry.signed
                  ? <><CheckIcon aria-hidden="true" /><span>{t("store.signed")}</span></>
                  : <span>{sourceKindLabel}</span>}
              {entry.ai ? <><span>·</span><AiBadge /></> : null}
              {entry.developerVerified ? <><span>·</span><span>{t("store.verified")}</span></> : null}
            </div>
            <h1>{entry.title}{entry.fullAccess ? <span className="store-pill store-pill--danger">{t("store.fullAccessBadge")}</span> : null}</h1>
            <p className="store-app-head__tagline">{entry.summary || t("store.noDescription")}</p>
          </div>
          <div className="store-app-head__actions">
            <StoreAction entry={entry} app={app} installing={installing} busy={busy} onInstall={onInstall} onOpen={onOpen} onUninstall={onUninstall} />
            <Button variant="secondary" size="md" onClick={() => onDeveloper(entry)}>{publisherLabel(entry)}<ArrowIcon aria-hidden="true" /></Button>
          </div>
        </div>
      </header>

      {installState ? <GroupContainer className="store-detail-install">
        <GroupRow className="shell-install-progress-row">
          <PackageInstallProgress status={installState} appId={entry.id} />
        </GroupRow>
      </GroupContainer> : null}
      {error ? <p className="store-source-error" role="alert">{error}</p> : null}
      {isUnverifiedSystemEntry(entry) ? <p className="store-community-note store-community-note--warning" role="alert">
        <ShieldIcon aria-hidden="true" />
        <span><strong>{t("store.systemUnsignedBadge")}.</strong> {t("store.systemUnsignedWarning")}</span>
      </p> : null}
      {entry.alpha ? <p className="store-community-note store-community-note--warning" role="note">
        <ShieldIcon aria-hidden="true" />
        <span><strong>{t("store.alphaBadge")}.</strong> {t("store.alphaNotice", { title: entry.title })}</span>
      </p> : null}
      {entry.fullAccess ? <p className="store-full-access-warning">
        <strong>{t("store.fullAccessTitle")}</strong>
        {" "}{t("store.fullAccessWarning", { title: entry.title })}{" "}
        {t("store.fullAccessLiability")}
      </p> : null}

      <dl className="store-app-metadata" aria-label={t("store.appDetails")}>
        <div><dt>{t("store.labelVersion")}</dt><dd>v{entry.version}</dd></div>
        <div><dt>{t("store.category")}</dt><dd>{entry.categories[0]
          ? <button type="button" className="store-link-button" onClick={() => onCategory(entry.categories[0]!)}>{entry.categories[0]}</button>
          : "—"}</dd></div>
        <div><dt>{t("store.runtime")}</dt><dd>{runtimeLabel}</dd></div>
        {entry.ai ? <div><dt>{t("store.ai")}</dt><dd>{t("store.aiCreated")}</dd></div> : null}
        <div><dt>{t("store.developer")}</dt><dd>{entry.developer
          ? <button type="button" className="store-link-button" onClick={() => onDeveloper(entry)}>{entry.developer}</button>
          : publisherLabel(entry)}</dd></div>
        <div><dt>{t("store.signed")}</dt><dd>{entry.alpha ? t("store.alphaPreview") : entry.signed ? t("store.signedBy", { name: entry.publisher || entry.sourceName }) : t("store.unsigned")}</dd></div>
        <div><dt>{t("store.maintainedBy")}</dt><dd>{entry.maintainer
          ? entry.maintainer
          : entry.submittedBy
            ? <>{`@${entry.submittedBy}`} <a href={`https://github.com/${encodeURIComponent(entry.submittedBy)}`} target="_blank" rel="noreferrer">GitHub</a></>
            : "—"}</dd></div>
        {entry.license ? <div><dt>{t("store.license")}</dt><dd>{entry.license}</dd></div> : null}
        {distributionLabel ? <div><dt>{t("store.distribution")}</dt><dd>{distributionLabel}</dd></div> : null}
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
          {entry.infoBox ? <AppInfoBox info={entry.infoBox} /> : null}
          <section className="store-app-section" id={`${versionId}-about`}>
            <span className="store-kicker">{t("store.about")}</span>
            <h2>{t("store.about")} {entry.title}</h2>
            {entry.description
              ? <MarkdownDocument source={entry.description} className="store-markdown" />
              : <p>{entry.summary || t("store.noDescription")}</p>}
          </section>

          {entry.services?.length ? <section className="store-app-section store-runtime-services">
            <span className="store-kicker">{t("store.whatItInstalls")}</span>
            <h2>{t("store.whatItInstalls")} <span className="store-service-count">{t(entry.services.length === 1 ? "store.containersOne" : "store.containersMany", { count: entry.services.length })}</span></h2>
            <p>{t(entry.services.length === 1 ? "store.whatItInstallsHelp" : "store.whatItInstallsHelpMany", { count: entry.services.length })}</p>
            <div className="store-service-grid">
              {entry.services.map((service) => {
                const role = serviceRole(service);
                return <article className="store-service-card" key={service.id}>
                  <span className="store-service-card__logo">
                    {role === "app"
                      ? <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
                      : <ContainerGlyph />}
                  </span>
                  <span className="store-service-card__body">
                    <span className="store-service-card__eyebrow">
                      <span className="store-service-card__role">{t(`store.serviceRole.${role}`)}</span>
                      {role !== "app" ? <span className="store-service-card__sharing" data-shareable={service.shareable === true}>{t(service.shareable ? "store.serviceShareable" : "store.serviceDedicated")}</span> : null}
                    </span>
                    <strong>{serviceName(service.id, service.kind, entry.title)}</strong>
                    <code title={service.image}>{serviceRepository(service.image)}</code>
                    {service.dependsOn?.length ? <small>{t("store.serviceStartsAfter", { services: service.dependsOn.join(", ") })}</small> : null}
                    {service.minVersion ? <small>{t("store.serviceMinVersion", { version: service.minVersion })}</small> : null}
                    {service.fixedVersion ? <small>{t("store.serviceFixedVersion", { version: service.fixedVersion })}</small> : null}
                  </span>
                </article>;
              })}
            </div>
          </section> : null}

          {entry.requires?.length ? <section className="store-app-section store-app-requirements">
            <span className="store-kicker">{t("store.requirements")}</span>
            <h2>{t("store.requirementsTitle")}</h2>
            <p>{t("store.requirementsHelp", { title: entry.title })}</p>
            <div className="store-requirement-grid">
              {entry.requires.map((requirement, index) => {
                const appId = requirementAppId(requirement);
                const target = appId
                  ? catalog.find((candidate) => candidate.id === appId && candidate.sourceId === entry.sourceId)
                    ?? catalog.find((candidate) => candidate.id === appId)
                  : undefined;
                const label = target?.title ?? appId ?? requirement.capability ?? t("store.componentUnknown");
                const role = requirement.role ?? (requirement.capability ? "service" : "component");
                const summary = target?.summary || (target ? t("store.noDescription") : t("store.requirementMissing"));
                const content = <>
                  <span className="store-requirement-card__logo"><AppArtwork id={target?.id ?? appId ?? requirement.capability ?? "requirement"} title={label} iconUrl={target?.iconUrl} /></span>
                  <span className="store-requirement-card__body">
                    <span className="store-requirement-card__role">{t(`store.requirementRole.${role}`)}</span>
                    <strong>{label}</strong>
                    <small>{summary}</small>
                    {requirement.minVersion ? <small className="store-requirement-card__version">{t("store.requirementMinVersion", { version: requirement.minVersion })}</small> : null}
                  </span>
                  {target ? <span className="store-requirement-card__more" aria-hidden="true"><ArrowIcon /></span> : null}
                </>;
                return target
                  ? <button type="button" className="store-requirement-card" key={`${appId ?? requirement.capability ?? "requirement"}:${index}`} onClick={() => onDetails(target)}>{content}</button>
                  : <div className="store-requirement-card" data-missing="true" key={`${appId ?? requirement.capability ?? "requirement"}:${index}`}>{content}</div>;
              })}
            </div>
          </section> : null}

          {technicalDetails.length ? <section className="store-app-section store-technical-details">
            <span className="store-kicker">{t("store.technicalDetails")}</span>
            <h2>{t("store.technicalDetails")}</h2>
            <dl>
              {technicalDetails.map((detail) => <div key={detail.label}>
                <dt>{detail.label}</dt>
                <dd>{detail.values.length === 1
                  ? detail.values[0]
                  : <ul>{detail.values.map((value) => <li key={value}>{value}</li>)}</ul>}</dd>
              </div>)}
            </dl>
          </section> : null}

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
          {!entry.alpha ? <section className="store-app-section store-version-card" id={`${versionId}-versions`}>
            <h2>{t("store.versionHistory")}</h2>
            <p>{t("store.versionHistoryHelp")}</p>
            {currentRelease.vulnerable ? <p className="store-version-warning" role="alert">
              {t("store.versionAffectedHelp")}
              {currentRelease.advisories?.length ? ` ${currentRelease.advisories.map((advisory) => advisory.id).join(", ")}` : ""}
            </p> : null}
            {showReleaseLines ? <div className="store-release-lines">
              <h3>{t("store.releaseLines")}</h3>
              <p>{t("store.releaseLinesHelp")}</p>
              <ul className="store-release-line-list">
                {maintainedLines.map((line) => {
                  const linePackage = line.packageUrl ?? (line.version === entry.version ? entry.packageUrl : undefined);
                  const lineRelease: StoreAppRelease = {
                    version: line.version,
                    releaseNotes: "",
                    ...(linePackage ? { packageUrl: linePackage } : {}),
                    ...(entry.signed !== undefined ? { signed: entry.signed } : {}),
                    ...(line.channel ? { channel: line.channel } : {}),
                    ...(line.security ? { security: line.security } : {})
                  };
                  return <li className="store-release-line" key={`${line.id}:${line.channel}`}>
                    <div className="store-release-line__head">
                      <strong>{line.label}</strong>
                      {line.channel !== "stable" ? <span className="store-release-line__channel">{line.channel}</span> : null}
                      {line.status === "lts" ? <span className="store-release-line__status" data-status="lts">{t("store.releaseLineLts")}</span> : null}
                      {line.status === "eol" || line.status === "deprecated" ? <span className="store-release-line__status" data-status="eol">{t("store.releaseLineEol")}</span> : null}
                      {line.recommended ? <span className="store-version-list__status" data-status="current">{t("store.releaseLineRecommended")}</span> : null}
                      {line.security ? <span className="store-version-list__security" data-severity={line.security.severity ?? "medium"}>{t("store.versionSecurity")}</span> : null}
                    </div>
                    <p>
                      {t("store.releaseLineVersion", { version: line.version })}
                      {line.publishedAt ? <> · <time dateTime={line.publishedAt}>{releaseDate.format(new Date(line.publishedAt))}</time></> : null}
                      {line.until ? <> · {t("store.releaseLineUntil", { date: releaseDate.format(new Date(line.until)) })}</> : null}
                    </p>
                    {line.security?.summary ? <p className="store-version-list__security-note">{line.security.summary}</p> : null}
                    <div className="store-version-list__actions">
                      {demo
                        ? <span>{t("store.demoOnly")}</span>
                        : <>
                          {linePackage ? <a href={linePackage} target="_blank" rel="noreferrer">{t("store.versionDownload")}</a> : <span>{t("store.versionUnavailable")}</span>}
                          <Button variant="secondary" size="sm" disabled={!linePackage || busy} onClick={() => onInstall(entry, lineRelease)}>{t("store.versionInstall", { version: line.version })}</Button>
                        </>}
                    </div>
                  </li>;
                })}
              </ul>
            </div> : null}
            <ol className="store-version-list">{releases.slice(0, 1).map(versionRow)}</ol>
            {releases.length > 1 ? <Button variant="secondary" size="sm" className="store-version-list__more" onClick={() => setVersionsOpen(true)}>{t("store.versionShowAll", { count: releases.length })}</Button> : null}
            <RumahlModal open={versionsOpen} onClose={() => setVersionsOpen(false)} title={t("store.versionHistory")} application={t("store.title")} closeLabel={t("store.close")} className="store-version-modal"
              actions={<Button variant="secondary" onClick={() => setVersionsOpen(false)}>{t("store.close")}</Button>}>
              <p className="store-version-dialog__lead">{t("store.versionDialogHelp")}</p>
              <div className="store-version-filters">
                <label className="store-version-filter">
                  <span>{t("store.versionSearch")}</span>
                  <input type="search" value={versionQuery} onChange={(event) => setVersionQuery(event.target.value)} placeholder={t("store.versionSearchPlaceholder")} />
                </label>
                <label className="store-version-filter">
                  <span>{t("store.versionFilterLine")}</span>
                  <select value={versionLineFilter} onChange={(event) => setVersionLineFilter(event.target.value)}>
                    <option value="all">{t("store.versionAllLines", { count: releases.length })}</option>
                    {lineOptions.map((line) => <option key={line.id} value={line.id}>{line.label} ({line.count})</option>)}
                  </select>
                </label>
                <label className="store-version-filter">
                  <span>{t("store.versionFilterShow")}</span>
                  <select value={versionKindFilter} onChange={(event) => setVersionKindFilter(event.target.value as typeof versionKindFilter)}>
                    <option value="all">{t("store.versionAll")}</option>
                    <option value="security">{t("store.versionSecurityOnly")}</option>
                    <option value="affected">{t("store.versionAffectedOnly")}</option>
                    <option value="current">{t("store.versionCurrentOnly")}</option>
                  </select>
                </label>
              </div>
              {filteredReleases.length
                ? <ol className="store-version-list store-version-list--modal">{filteredReleases.map(versionRow)}</ol>
                : <p className="store-version-dialog__empty">{t("store.versionNoMatches")}</p>}
            </RumahlModal>
          </section> : null}

          <section className="store-app-details">
            <span className="store-kicker">{t("store.appDetails")}</span>
            <dl>
              {entry.ai ? <div><dt>{t("store.ai")}</dt><dd>{t("store.aiCreated")}</dd></div> : null}
              <div><dt>{t("store.lifecycle")}</dt><dd>{lifecycleLabel}</dd></div>
              <div><dt>{t("store.sourceCode")}</dt><dd>{entry.sourceUrl
                ? <a href={entry.sourceUrl} target="_blank" rel="noreferrer">{t("store.openProject")} ↗</a>
                : "—"}</dd></div>
              <div><dt>{entry.distribution ? t("store.downloadSource") : t("store.package")}</dt><dd><a href={entry.distribution?.source ?? entry.packageUrl} target="_blank" rel="noreferrer">{entry.distribution ? t("store.openSource") : t("store.openPackage")} ↗</a></dd></div>
              {entry.distribution?.package ? <div><dt>{t("store.upstreamPackage")}</dt><dd><code>{entry.distribution.package}</code></dd></div> : null}
              {entry.distribution?.terms ? <div><dt>{t("store.terms")}</dt><dd><a href={entry.distribution.terms} target="_blank" rel="noreferrer">{t("store.openTerms")} ↗</a></dd></div> : null}
              <div><dt>{t("store.labelAppId")}</dt><dd><code>{entry.id}</code></dd></div>
            </dl>
          </section>

          <div className="store-trust"><ShieldIcon aria-hidden="true" /><div><strong>{t("store.trustedPackages")}</strong><p>{t("store.trustedPackagesHelp")}</p></div></div>
        </aside>
      </div>

      {related.length ? <section className="store-related">
        <StoreSectionHead kicker={t("store.more")} title={t("store.relatedApps")} action={<Button variant="ghost" size="sm" onClick={onBrowseAll} rightIcon={<ArrowIcon />}>{t("store.allApps")}</Button>} />
        <div className="store-app-list-grid">{related.map((item) => <StoreAppListCard key={entryKey(item)} entry={item} app={undefined} onDetails={onDetails} />)}</div>
      </section> : null}
    </article>
  </div>;
}

function StoreAppListCard({ entry, app, onDetails }: {
  entry: StoreAppEntry;
  app: InstalledApp | undefined;
  onDetails: (entry: StoreAppEntry) => void;
}) {
  const { t } = useI18n();
  const tone = categoryTone(entry.categories[0]);
  const system = app?.system ?? entry.system;
  return <button type="button" className="store-app-list-card" data-app-accent data-tone={tone} onClick={() => onDetails(entry)}>
    <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
    <span className="store-app-list-card__body">
      <strong>{entry.title}</strong>
      {system || isUnverifiedSystemEntry(entry) || entry.ai || app ? <span className="store-app-list-card__badges">
        {entry.ai ? <AiBadge compact /> : null}
        {system ? <span className="store-pill store-pill--system">{t(system === "service" ? "store.systemService" : "store.systemApp")}</span> : null}
        {isUnverifiedSystemEntry(entry) ? <span className="store-pill store-pill--warning">{t("store.unsigned")}</span> : null}
        {app ? <span className="store-pill store-pill--installed">{t("store.installedShort")}</span> : null}
      </span> : null}
      <span className="store-app-list-card__summary">{entry.summary || t("store.noDescription")}</span>
      {entry.services?.length ? <span className="store-app-list-card__services">{t(entry.services.length === 1 ? "store.containersOne" : "store.containersMany", { count: entry.services.length })}</span> : null}
      {entry.requires?.length ? <span className="store-app-list-card__requires">{t(entry.requires.length === 1 ? "store.requiresOne" : "store.requiresMany", { count: entry.requires.length })}</span> : null}
    </span>
    <span className="store-app-list-card__action" aria-hidden="true">{t("store.view")}</span>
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
      {entry.ai ? <AiBadge compact /> : null}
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

function StoreDiscoverHome({ entries, featured, popular, recent, categories, collections, themes, feature, featureApps, demo, installed, onDetails, onCategory, onBrowseAll, onCollections, onManageThemes, onFeatureTarget }: {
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
  onCategory: (category: string) => void;
  onBrowseAll: () => void;
  onCollections: () => void;
  onManageThemes: () => void;
  onFeatureTarget: () => void;
}) {
  const { t } = useI18n();
  const slides = (featured.length ? featured : entries).slice(0, 6);
  const slideKey = slides.map(entryKey).join("|");
  const [slide, setSlide] = useState(0);
  useEffect(() => setSlide(0), [slideKey]);
  const index = Math.min(slide, Math.max(slides.length - 1, 0));
  const current = slides[index];
  const move = (next: number) => { if (slides.length > 1) setSlide((next + slides.length) % slides.length); };
  const ready = entries.filter((entry) => !entry.alpha && !installed(entry)).slice(0, 6);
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
        <StorePromoCard entry={current} onDetails={onDetails} />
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
        {ready.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} />)}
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
        <div className="store-app-list-grid">{popular.slice(0, 4).map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} />)}</div>
      </section> : null}
      {recent.length ? <section>
        <StoreSectionHead title={t("store.newArrivals")} />
        <div className="store-app-list-grid">{recent.slice(0, 4).map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={onDetails} />)}</div>
      </section> : null}
    </div> : null}

    <section className="store-section">
      <StoreSectionHead title={t("store.themesForShell")} action={<Button variant="ghost" size="sm" onClick={onManageThemes} rightIcon={<ArrowIcon />}>{t("store.manageThemes")}</Button>} />
      {themes.length ? <div className="store-theme-row">
        {themes.slice(0, 3).map((theme) => <StoreThemeCard key={`${theme.sourceId}:${theme.id}`} theme={theme} />)}
      </div> : <p className="store-theme-empty">{t("store.noCatalogThemes")}</p>}
    </section>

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
  const topbarWidth = useElementWidth(topbarHost);
  const stackedTitlebar = topbarHost !== null && topbarWidth > 0 && topbarWidth < 760;
  const sources = useStoreSources();
  const catalog = useAppCatalog();
  const installFeature = useFeature("app.install");
  const [states, setStates] = useState<Record<string, SourceState>>({});
  const [sourceFilter, setSourceFilter] = useState<string>("all");
  const [categoryFilter, setCategoryFilter] = useState<string | null>(null);
  const [view, setView] = useState<StoreView>("discover");
  const [query, setQuery] = useState("");
  const [previewQuery, setPreviewQuery] = useState("");
  const [previewOpen, setPreviewOpen] = useState(false);
  const [previewIndex, setPreviewIndex] = useState(-1);
  const [catalogSort, setCatalogSort] = useState<"az" | "featured">("az");
  const [catalogAvailability, setCatalogAvailability] = useState<"all" | "installable">("all");
  const [searchFocusTick, setSearchFocusTick] = useState(0);
  const [reload, setReload] = useState(0);
  const [installing, setInstalling] = useState<string | null>(null);
  const [installProgress, setInstallProgress] = useState<string | null>(null);
  const [installState, setInstallState] = useState<PackageInstallStatus | null>(null);
  const [currentOperation, setCurrentOperation] = useState<AppOperation | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [details, setDetails] = useState<Record<string, StoreAppEntry>>({});
  const [focusVersion, setFocusVersion] = useState<string | null>(null);
  const [developerKey, setDeveloperKey] = useState<string | null>(null);
  const [developerOriginKey, setDeveloperOriginKey] = useState<string | null>(null);
  const [certificate, setCertificate] = useState<{ host: string; fingerprint: string; sourceName: string } | null>(null);
  const [trusting, setTrusting] = useState(false);
  const [trustError, setTrustError] = useState(false);
  const [systemPrompt, setSystemPrompt] = useState<{ entry: StoreAppEntry; release?: StoreAppRelease; then?: () => void | Promise<void> } | null>(null);
  const [fullAccessPrompt, setFullAccessPrompt] = useState<{ entry: StoreAppEntry; release?: StoreAppRelease; then?: () => void | Promise<void> } | null>(null);
  const [distributionPrompt, setDistributionPrompt] = useState<{ entry: StoreAppEntry; release?: StoreAppRelease; installable: boolean } | null>(null);
  const [componentPrompt, setComponentPrompt] = useState<{ entry: StoreAppEntry; release?: StoreAppRelease; system: boolean; required: SystemComponentRequiredError } | null>(null);
  const [uninstallPrompt, setUninstallPrompt] = useState<InstalledApp | null>(null);
  const [uninstallDependents, setUninstallDependents] = useState<AppDependency[]>([]);
  const [uninstalling, setUninstalling] = useState(false);
  const [customZip, setCustomZip] = useState<CustomPackageZip | null>(null);
  const [customAccepted, setCustomAccepted] = useState(false);
  const [customInstalling, setCustomInstalling] = useState(false);
  const [customError, setCustomError] = useState<string | null>(null);
  const customInputRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const searchFieldRef = useRef<HTMLDivElement>(null);
  const previewRef = useRef<HTMLDivElement>(null);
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
    setStates((previous) => ({
      ...Object.fromEntries(enabled.map((source) => [source.id, previous[source.id] ?? { status: "loading", apps: [], themes: [], editorial: null }])),
      ...(enabled.length === 0
        ? { [LINUX_RUNTIME_ALPHA_SOURCE.id]: { status: "ready", apps: LINUX_RUNTIME_ALPHA_APPS, themes: [], editorial: null } }
        : {})
    }));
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
    if (sourceFilter !== "all" && sourceFilter !== LINUX_RUNTIME_ALPHA_SOURCE.id &&
        !sources.sources.some((source) => source.id === sourceFilter && source.enabled)) {
      setSourceFilter("all");
      setSelectedKey(null);
      setDeveloperKey(null);
      setDeveloperOriginKey(null);
    }
    if (sourceFilter === LINUX_RUNTIME_ALPHA_SOURCE.id &&
        sources.sources.some((source) => source.enabled)) {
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
  useEffect(() => {
    if (!previewOpen) return;
    const close = (event: PointerEvent) => {
      const target = event.target;
      if (target instanceof Node && previewRef.current?.contains(target)) return;
      setPreviewOpen(false);
      setPreviewIndex(-1);
    };
    document.addEventListener("pointerdown", close);
    return () => document.removeEventListener("pointerdown", close);
  }, [previewOpen]);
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

  const enabledSources = useMemo(() => {
    const enabled = sources.sources.filter((source) => source.enabled);
    // The built-in browser catalogue is the empty-state fallback. Once a real
    // source is configured it is the authority, so the same app ids do not
    // appear twice with different install paths.
    return enabled.length ? enabled : [LINUX_RUNTIME_ALPHA_SOURCE];
  }, [sources.sources]);
  const allEntries = useMemo(() => enabledSources.flatMap((source) =>
    source.id === LINUX_RUNTIME_ALPHA_SOURCE.id ? LINUX_RUNTIME_ALPHA_APPS : states[source.id]?.apps ?? []
  ).map(withFirstPartyDetails), [enabledSources, states]);
  useEffect(() => {
    for (const entry of allEntries) {
      if (entry.iconUrl) rememberStoreAppIcon(entry.id, entry.iconUrl);
    }
  }, [allEntries]);
  const loading = Boolean(live) && enabledSources.some((source) =>
    source.id !== LINUX_RUNTIME_ALPHA_SOURCE.id && (!states[source.id] || states[source.id]?.status === "loading")
  );
  const failing = enabledSources.filter((source) =>
    source.id !== LINUX_RUNTIME_ALPHA_SOURCE.id && states[source.id]?.status === "error"
  );
  const installed = (entry: StoreAppEntry) => catalog.apps.find((app) => app.id === entry.id);
  const activeOperationProgress = useMemo(() => {
    const operations = catalog.operations ?? [];
    let operation: { action: string; stage: string; state: string; detail: string | null } | undefined = currentOperation?.state === "running" ? currentOperation : undefined;
    if (!operation && selectedKey) {
      const appId = selectedKey.slice(selectedKey.lastIndexOf(":") + 1);
      operation = operations.find((candidate) => candidate.appId === appId);
    }
    if (!operation && !selectedKey && !developerKey) operation = operations[0];
    if (!operation || operation.state !== "running") return null;
    const detail = operation.detail && !isTechnicalDetail(operation.detail) ? operation.detail : null;
    return [appOperationActionLabel(t, operation.action), operationStageLabel(t, operation.stage), detail].filter(Boolean).join(" · ");
  }, [catalog.operations, currentOperation, developerKey, selectedKey, t]);

  useEffect(() => {
    if (!launchRequest || loading || selectedKey) return;
    const key = windowLocation ?? "";
    if (launchHandled.current === key) return;
    const entry = allEntries.find((item) => item.id === launchRequest.appId);
    if (!entry) return;
    launchHandled.current = key;
    openDetails(entry, launchRequest.version || null);
  }, [launchRequest, allEntries, loading, selectedKey, windowLocation]);
  const selectedSummary = selectedKey ? allEntries.find((entry) => entryKey(entry) === selectedKey) ?? null : null;
  const selected = selectedSummary ? details[selectedKey!] ?? selectedSummary : null;
  useEffect(() => {
    if (!live || !selectedKey || !selectedSummary || details[selectedKey] || !selectedSummary.detailUrl) return;
    const source = enabledSources.find((item) => item.id === selectedSummary.sourceId);
    if (!source) return;
    const controller = new AbortController();
    void fetchStoreAppDetail(live.request, source, selectedSummary, controller.signal)
      .then((detail) => {
        if (!controller.signal.aborted) setDetails((current) => ({...current, [selectedKey]: detail}));
      })
      .catch(() => {});
    return () => controller.abort();
  }, [live, selectedKey, selectedSummary, details, enabledSources]);
  const selectedApp = selected ? installed(selected) : undefined;
  const selectedActiveOperation = selected
    ? catalog.operations.find((operation) => operation.appId === selected.id && (operation.action === "install" || operation.action === "update"))
    : undefined;
  const selectedInstallState: PackageInstallStatus | null = selected
    ? installing === entryKey(selected) && installState
      ? installState
      : selectedActiveOperation
        ? { stage: "operation", operationStage: selectedActiveOperation.stage, operationDetail: selectedActiveOperation.detail }
        : null
    : null;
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
  const previewEntries = useMemo(
    () => previewMatches(allEntries, previewQuery, new Set(catalog.apps.map((app) => app.id))),
    [allEntries, previewQuery, catalog.apps],
  );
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
    const base = sourceEntries.filter((entry) => categoryFilter === null || entry.categories.includes(categoryFilter));
    const matched = query.trim() ? new Set(searchStoreApps(base, query).map((entry) => entryKey(entry))) : null;
    return base
      .filter((entry) => !matched || matched.has(entryKey(entry)))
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
  const libraryEntries = useMemo(() => catalog.apps
    .filter((app) => app.system !== "service")
    .map((app) => ({ app, entry: allEntries.find((entry) => entry.id === app.id) }))
    .filter(({ app, entry }) => !query.trim() || `${app.title} ${app.id} ${entry?.publisher ?? ""}`.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())), [allEntries, catalog.apps, query]);
  const installingApps = useMemo<StoreInstallingItem[]>(() => {
    const rows: StoreInstallingItem[] = (catalog.operations ?? [])
      .filter((operation) => operation.state === "running" && (operation.action === "install" || operation.action === "update"))
      .map((operation) => {
        const entry = operation.appId ? allEntries.find((candidate) => candidate.id === operation.appId) : undefined;
        return {
          key: operation.operationId,
          appId: operation.appId,
          title: operation.title?.trim() || entry?.title || operation.appId || t("store.installLogUnknownApp"),
          iconUrl: entry?.iconUrl ?? null,
          status: { stage: "operation", operationStage: operation.stage, operationDetail: operation.detail },
          entry,
        };
      });
    if (installing && installState) {
      const entry = allEntries.find((candidate) => entryKey(candidate) === installing);
      const appId = entry?.id ?? installing.slice(installing.lastIndexOf(":") + 1) ?? null;
      const active = rows.find((row) => row.appId === appId);
      if (active) {
        active.status = installState;
      } else {
        rows.unshift({
          key: `local:${appId ?? installing}`,
          appId,
          title: entry?.title || t("store.installLogUnknownApp"),
          iconUrl: entry?.iconUrl ?? null,
          status: installState,
          entry,
        });
      }
    }
    return rows;
  }, [catalog.operations, catalog.apps, allEntries, installing, installState, t]);
  const installedFallback = (app: InstalledApp): StoreAppEntry => withFirstPartyDetails({
    sourceId: "installed",
    sourceName: t("store.onDevice"),
    id: app.id,
    title: app.title,
    version: app.version,
    summary: t("store.installedApp"),
    publisher: "",
    packageUrl: "",
    versionHistory: [],
    categories: [],
    iconUrl: null,
    screenshots: [],
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    searchTags: [],
    fullAccess: false,
    signed: false,
    ...(app.runtime ? { runtime: app.runtime } : {}),
    ...(app.lifecycle ? { lifecycle: app.lifecycle } : {}),
    ...(app.system ? { system: app.system } : {})
  });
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
    { id: "library", label: t("store.libraryTab"), icon: <WindowStackIcon aria-hidden="true" /> },
    { id: "activity", label: t("store.installTab"), icon: <DocumentIcon aria-hidden="true" /> },
    { id: "search", label: t("store.searchTab"), icon: <SearchIcon aria-hidden="true" /> }
  ];
  const navigateFromIsland = (id: string) => {
    if (id === "discover") discover();
    else if (id === "all") browseAll();
    else if (id === "categories") showOverview("categories");
    else if (id === "library") showLibrary();
    else if (id === "sources") showOverview("sources");
    else if (id === "activity") showActivity();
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
  const showActivity = () => {
    setView("activity");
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
  const updatePreviewQuery = (value: string) => {
    setPreviewQuery(value);
    setPreviewOpen(Boolean(value.trim()));
    setPreviewIndex(-1);
  };
  const selectPreviewEntry = (entry: StoreAppEntry) => {
    setPreviewOpen(false);
    setPreviewIndex(-1);
    openDetails(entry);
  };
  const submitPreview = () => {
    setQuery(previewQuery);
    setPreviewOpen(false);
    setPreviewIndex(-1);
    openSearch();
  };
  useEffect(() => {
    setPreviewQuery(query);
  }, [query]);
  const previewKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      setPreviewOpen(false);
      setPreviewIndex(-1);
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!previewOpen) {
        setPreviewOpen(Boolean(previewQuery.trim()));
        setPreviewIndex(-1);
        return;
      }
      if (!previewEntries.length) return;
      setPreviewIndex((index) => {
        if (event.key === "ArrowDown") return index >= previewEntries.length - 1 ? 0 : index + 1;
        return index <= 0 ? previewEntries.length - 1 : index - 1;
      });
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      const selected = previewIndex >= 0 ? previewEntries[previewIndex] : undefined;
      if (selected) selectPreviewEntry(selected);
      else submitPreview();
    }
  };

  const openInstalled = (app: InstalledApp) => {
    if (!app.launchable && app.runtime === "container") {
      open(`/settings/apps/${encodeURIComponent(app.id)}`);
      return;
    }
    open(appPath(app.id));
  };

  const runInstall = async (entry: StoreAppEntry, release: StoreAppRelease | undefined, system: boolean): Promise<boolean> => {
    if (!live || installing || customInstalling || installFeature.state !== "ready" ||
        catalog.operations.some((operation) => operation.appId === entry.id && (operation.action === "install" || operation.action === "update"))) return false;
    if (live.demo) {
      setError(t("store.demoOnly"));
      return false;
    }
    if (release && !release.packageUrl) {
      setError(t("store.versionUnavailable"));
      return false;
    }
    const target = release
      ? { ...entry, version: release.version, packageUrl: release.packageUrl! }
      : entry;
    if (target.iconUrl) rememberStoreAppIcon(target.id, target.iconUrl);
    const updating = Boolean(catalog.apps.find((app) => app.id === entry.id));
    setInstalling(entryKey(entry));
    setError(null);
    const action = updating ? "update" : "install";
    const controller = new AbortController();
    try {
      await installStorePackage(live.request, target, controller.signal, action, (status) => {
        setInstallState(status);
        setInstallProgress(packageInstallLabel(t, status));
      }, system ? "system-store" : "store");
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      showToast({ title: entry.title, message: updating ? t("store.updated") : t("store.installed"), variant: "success" });
      return true;
    } catch (failure) {
      if (failure instanceof SystemComponentRequiredError) {
        setComponentPrompt({ entry, ...(release ? { release } : {}), system, required: failure });
        setError(null);
        return false;
      }
      if (failure instanceof UntrustedCertificateError) {
        setCertificate({ host: failure.host, fingerprint: failure.fingerprint, sourceName: entry.sourceName });
      } else {
        const existing = catalog.apps.find((app) => app.id === entry.id);
        const reason = formatAppActionError(t, failure);
        setError(release && existing && release.version !== existing.version
          ? `${t("store.versionInstallFailed", { title: entry.title, version: release.version })} ${reason}`
          : updating
            ? `${t("store.updateFailed", { title: entry.title })} ${reason}`
            : `${t("store.installFailed", { title: entry.title })} ${reason}`);
      }
      return false;
    } finally {
      setInstalling(null);
      setInstallProgress(null);
      setInstallState(null);
    }
  };

  const install = async (entry: StoreAppEntry, release?: StoreAppRelease, then?: () => void | Promise<void>) => {
    if (entry.fullAccess) {
      setFullAccessPrompt({ entry, ...(release ? { release } : {}), ...(then ? { then } : {}) });
      return;
    }
    await installApproved(entry, release, then);
  };

  const installApproved = async (entry: StoreAppEntry, release?: StoreAppRelease, then?: () => void | Promise<void>) => {
    if (entry.alpha || entry.distribution?.type === "external") {
      setDistributionPrompt({ entry, ...(release ? { release } : {}), installable: false });
      return;
    }
    if (entry.distribution?.type === "upstream") {
      setDistributionPrompt({ entry, ...(release ? { release } : {}), installable: true });
      return;
    }
    if (entry.system) {
      const source = sources.sources.find((candidate) => candidate.id === entry.sourceId);
      if (source && storeSourceKind(source) !== "official" && !isLocalDeveloperStore(source)) {
        setError(t("store.systemUnsignedWarning"));
        return;
      }
      if (!live || live.demo || installFeature.state !== "ready") {
        if (await runInstall(entry, release, true)) await then?.();
      } else {
        setSystemPrompt({ entry, ...(release ? { release } : {}), ...(then ? { then } : {}) });
      }
      return;
    }
    if (await runInstall(entry, release, false)) await then?.();
  };

  const confirmFullAccess = () => {
    const pending = fullAccessPrompt;
    setFullAccessPrompt(null);
    if (pending) void installApproved(pending.entry, pending.release, pending.then);
  };

  const confirmSystemInstall = async () => {
    const pending = systemPrompt;
    if (!pending) return;
    setSystemPrompt(null);
    if (await runInstall(pending.entry, pending.release, true)) await pending.then?.();
  };

  const confirmComponent = async () => {
    const pending = componentPrompt;
    if (!pending) return;
    setComponentPrompt(null);
    const component = pending.required.component
      ? allEntries.find((entry) => entry.id === pending.required.component)
      : undefined;
    if (!component) {
      setError(t("store.componentMissing", { component: pending.required.component ?? pending.required.capability }));
      return;
    }
    await install(component, undefined, async () => {
      await runInstall(pending.entry, pending.release, pending.system);
    });
  };

  const requestUninstall = (app: InstalledApp) => {
    setUninstallPrompt(app);
    setUninstallDependents([]);
    if (!live) return;
    const controller = new AbortController();
    fetchAppDependents(live.request, app, controller.signal)
      .then((value) => { if (!controller.signal.aborted) setUninstallDependents(value); })
      .catch(() => { if (!controller.signal.aborted) setUninstallDependents([]); });
  };

  const confirmUninstall = async () => {
    const pending = uninstallPrompt;
    if (!pending || !live || uninstalling) return;
    setUninstalling(true);
    setError(null);
    try {
      await uninstallApp(live.request, pending, new AbortController().signal, uninstallDependents.length > 0, (operation) => {
        setCurrentOperation(operation);
        const detail = operation.detail && !isTechnicalDetail(operation.detail) ? operation.detail : null;
        setInstallProgress(operation.state === "running"
          ? [appOperationActionLabel(t, operation.action), operationStageLabel(t, operation.stage), detail].filter(Boolean).join(" · ")
          : null);
      });
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      showToast({ title: pending.title, message: t("store.uninstalled"), variant: "success" });
      setUninstallPrompt(null);
    } catch (failure) {
      setError(`${t("store.uninstallFailed", { title: pending.title })} ${formatAppActionError(t, failure)}`);
    } finally {
      setUninstalling(false);
      setInstallProgress(null);
      setCurrentOperation(null);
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

  const chooseCustomZip = async (file: File) => {
    setCustomError(null);
    setCustomAccepted(false);
    try {
      setCustomZip(await readCustomPackageZip(file));
    } catch (failure) {
      setCustomZip(null);
      setCustomError(failure instanceof CustomPackageError && failure.code === "too-large"
        ? t("store.customTooLarge")
        : t("store.customInvalid"));
    }
  };

  const closeCustomZip = () => {
    if (customInstalling) return;
    setCustomZip(null);
    setCustomAccepted(false);
    setCustomError(null);
  };

  const installCustomZip = async () => {
    if (!customZip || !live || live.demo || installing || customInstalling || !customAccepted) return;
    if (installFeature.state !== "ready") {
      setCustomError(t("store.installUnavailable"));
      return;
    }
    setCustomInstalling(true);
    setCustomError(null);
    const controller = new AbortController();
    try {
      await importPackage(live.request, customZip.files, browserProfile().id, controller.signal, "custom", true, {
        onUpdate: setCurrentOperation,
      });
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      showToast({ title: customZip.title, message: t("store.customInstalled"), variant: "success" });
      setCustomZip(null);
      setCustomAccepted(false);
    } catch (failure) {
      setCustomError(`${t("store.customInstallFailed")} ${formatAppActionError(t, failure)}`);
    } finally {
      setCustomInstalling(false);
      setCurrentOperation(null);
    }
  };

  const searching = view === "search";
  const returnLabel = searching ? query.trim() ? t("store.results") : t("store.search") : query.trim() ? t("store.results") : view === "library" ? t("store.myApps") : view === "activity" ? t("store.installLog") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const detailBackLabel = developer ? developer.name : returnLabel;
  const headerKicker = searching ? query.trim() ? t("store.results") : t("store.searchTab") : view === "categories" ? t("store.browse") : view === "sources" ? t("store.catalog") : selected ? t("store.catalog") : query.trim() ? t("store.results") : view === "library" || view === "activity" ? t("store.library") : sourceFilter !== "all" ? t("store.source") : categoryFilter ? t("store.category") : view === "all" ? t("store.catalog") : t("store.today");
  const headerTitle = searching ? query.trim() ? t("store.resultsFor", { query: query.trim() }) : t("store.search") : view === "categories" ? t("store.categories") : view === "sources" ? t("store.sources") : selected ? selected.sourceName : query.trim() ? t("store.resultsFor", { query: query.trim() }) : view === "library" ? t("store.myApps") : view === "activity" ? t("store.installLog") : sourceFilter !== "all" ? sourceName : categoryFilter ?? (view === "all" ? t("store.allApps") : t("store.discover"));
  const headerHelp = searching ? query.trim() ? t("store.appCount", { count: entries.length }) : t("store.searchHelp") : view === "categories" ? t("store.categoriesHelp") : view === "sources" ? t("store.sourcesHelp") : selected ? selectedSourceHost ?? selected.sourceName : query.trim() ? t("store.appCount", { count: entries.length }) : view === "library" ? t("store.libraryHelp") : view === "activity" ? t("store.installLogHelp") : sourceFilter !== "all" ? t("store.appCount", { count: sourceEntries.length }) : categoryFilter ? t("store.appCount", { count: entries.length }) : view === "all" ? t("store.allAppsHelp") : t("store.headlineHelp");
  const headerAside = searching ? loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : query.trim() ? "" : t("store.appCount", { count: allEntries.length }) : view === "sources" || view === "categories" || view === "activity" ? "" : loading ? <LoadingStatus className="loading-status--inline" label={t("store.loading")} /> : view === "library" ? t("store.appCount", { count: libraryEntries.length }) : query.trim() || sourceFilter !== "all" || categoryFilter ? "" : view === "all" ? t("store.appCount", { count: entries.length }) : today;

  const searchLabel = view === "library" ? t("store.searchInstalled") : sourceFilter !== "all" ? t("store.searchInSource", { source: sourceName }) : t("store.search");
  const topbar = <div className="store-topbar">
    <div className="store-topbar__brand">
      <span className="store-topbar__mark" aria-hidden="true"><AppIcon app={{ id: "store", title: t("store.title"), system: true }} /></span>
      <strong>{t("store.title")}</strong>
    </div>
    {!stackedTitlebar ? <div className="store-topbar__search" ref={previewRef}>
      <RumahlInputGroup prefix={<SearchIcon aria-hidden="true" />} type="search" value={previewQuery}
        onChange={(event) => updatePreviewQuery(event.target.value)}
        onFocus={() => setPreviewOpen(Boolean(previewQuery.trim()))}
        onKeyDown={previewKeyDown}
        placeholder={searchLabel} aria-label={searchLabel}
        aria-expanded={previewOpen && Boolean(previewQuery.trim())}
        aria-controls="store-live-preview"
        aria-activedescendant={previewIndex >= 0 ? `store-live-preview-${previewIndex}` : undefined}
        suffix={previewQuery ? <IconButton label={t("store.clearSearch")} size="xs" variant="ghost" onClick={() => { updatePreviewQuery(""); setPreviewOpen(false); }}>×</IconButton> : undefined} />
      {previewOpen && previewQuery.trim() ? <div id="store-live-preview" className="store-live-preview" role="listbox" aria-label={t("store.search")}>
        {previewEntries.length === 0 ? <p className="store-live-preview__empty">{t("store.empty")}</p> : previewEntries.map((entry, index) => <button
          key={entryKey(entry)}
          id={`store-live-preview-${index}`}
          type="button"
          role="option"
          aria-selected={index === previewIndex}
          className={index === previewIndex ? "store-live-preview__item is-active" : "store-live-preview__item"}
          onMouseEnter={() => setPreviewIndex(index)}
          onClick={() => selectPreviewEntry(entry)}
        >
          <AppArtwork id={entry.id} title={entry.title} iconUrl={entry.iconUrl} />
          <span className="store-live-preview__copy">
            <strong>{entry.title}</strong>
            <small>{entry.summary || t("store.noDescription")}</small>
          </span>
          <span className="store-live-preview__tags">
            {entry.ai ? <AiBadge compact /> : null}
            {entry.system ? <span className="store-pill store-pill--system">{t(entry.system === "service" ? "store.systemService" : "store.systemApp")}</span> : null}
            {isUnverifiedSystemEntry(entry) ? <span className="store-pill store-pill--warning">{t("store.unsigned")}</span> : null}
            {installed(entry) ? <span className="store-pill store-pill--installed">{t("store.installedShort")}</span> : null}
          </span>
        </button>)}
        <button type="button" className="store-live-preview__all" onClick={submitPreview}>
          <SearchIcon aria-hidden="true" />
          <span>{t("store.viewAllResults")}</span>
          <ArrowIcon aria-hidden="true" />
        </button>
      </div> : null}
    </div> : null}
    <IconButton label={t("store.refresh")} title={t("store.refresh")} size="sm" variant="ghost" loading={loading} onClick={() => setReload((value) => value + 1)}><RefreshIcon /></IconButton>
  </div>;

  const customZipInput = <input ref={customInputRef} type="file" hidden accept=".zip,application/zip,application/x-zip-compressed"
    onChange={(event) => {
      const file = event.target.files?.[0];
      event.target.value = "";
      if (file) void chooseCustomZip(file);
    }} />;
  const customZipButton = <Button variant="secondary" disabled={customInstalling || !live || Boolean(live.demo) || installFeature.state !== "ready"}
    onClick={() => customInputRef.current?.click()}>{t("store.customChoose")}</Button>;
  const customZipBanner = <div className="store-custom-banner" role="note">
    <ShieldIcon aria-hidden="true" />
    <div>
      <strong>{t("store.customTitle")}</strong>
      <p>{t("store.customWarning")}</p>
      <p className="store-custom-banner__help">{t("store.customHelp")}</p>
    </div>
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
      {fullscreen || !topbarHost || stackedTitlebar ? <div className="store-inline-tools">
        <div className="store-inline-tools__search"><RumahlSearchField value={query} onValueChange={updateQuery} placeholder={searchLabel} aria-label={searchLabel} clearLabel={t("store.clearSearch")} /></div>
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
            <SidenavItem as="button" type="button" aria-current={view === "activity" ? "page" : undefined} onClick={showActivity} icon={<DocumentIcon />}>{t("store.installLog")}</SidenavItem>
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
          {selected ? <StoreDetail entry={selected} app={selectedApp} source={selectedSource} more={moreFromSource} catalog={allEntries} installing={installing === entryKey(selected) || Boolean(selectedActiveOperation)} busy={installing !== null || Boolean(selectedActiveOperation) || installFeature.state !== "ready"} initialVersion={focusVersion} error={error} installState={selectedInstallState}
            backLabel={detailBackLabel} onSource={() => selectSource(selected.sourceId)} onBack={closeDetails} onBrowseAll={browseAll} onCategory={selectCategory} onDetails={openDetails} onDeveloper={openDeveloper} onInstall={install} onOpen={openInstalled} onUninstall={requestUninstall} /> : developer ? <StoreDeveloper developer={developer.name} entries={developer.entries} backLabel={developerBackLabel} installing={installing} busy={installing !== null || installFeature.state !== "ready"} installed={installed} error={error} progress={installProgress ?? activeOperationProgress} onBack={closeDeveloper} onDetails={openDetails} onInstall={install} onOpen={openInstalled} onUninstall={requestUninstall} /> : <>
            {home || view === "all" ? null : <header className="store-page-head">
              <div>
                {view !== "activity" ? <p className="store-kicker">{headerKicker}</p> : null}
                <h1>{headerTitle}</h1>
                <p>{headerHelp}</p>
              </div>
              <div className="store-page-head__aside">
                {view === "library" ? <>{customZipButton}{customZipInput}</> : null}
                <span>{headerAside}</span>
              </div>
            </header>}

            {!home && view === "all" && filteredSourceKind === "community" ? <p className="store-community-note"><ShieldIcon aria-hidden="true" />{t("store.communitySourceNotice")}</p> : null}

            {view !== "activity" && failing.map((source) => <p className="store-source-error" role="status" key={source.id}>{t("store.sourceUnavailable", { name: source.name })}</p>)}
            {error ? <p className="store-source-error" role="alert">{error}</p> : null}
            {view !== "activity" && !(view === "library" && installingApps.length) && (installProgress || activeOperationProgress) ? <p className="store-operation-status" role="status">{installProgress ?? activeOperationProgress}</p> : null}
            {installFeature.state !== "ready" && !live?.demo ? <p className="store-source-error" role="status">{t("store.installUnavailable")}</p> : null}
            {view !== "library" && view !== "activity" && sources.sources.length === 0 && allEntries.length === 0 ? <section className="store-empty"><span className="store-empty__logo" aria-hidden="true"><AppIcon app={{ id: "store", title: t("store.title"), system: true }} /></span><h2>{t("store.noSources")}</h2><p>{t("store.noSourcesHelp")}</p><Button variant="primary" onClick={addOfficialStore}>{t("storeSources.addOfficial")}</Button><Button onClick={() => open("/settings/store")}>{t("store.addSource")}</Button></section> : null}
            {view !== "library" && view !== "activity" && loading && allEntries.length === 0 ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div> : null}

            {view === "search" ? <div className="store-search-page">
              <div className="store-search-page__field" ref={searchFieldRef}>
                <RumahlSearchField value={query} onValueChange={updateQuery} placeholder={t("store.search")}
                  aria-label={t("store.search")} clearLabel={t("store.clearSearch")} />
              </div>
              {query.trim()
                ? entries.length === 0 && !loading ? <section className="store-empty"><SearchIcon aria-hidden="true" /><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section>
                  : <div className="store-app-list-grid">{entries.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={openDetails} />)}</div>
                : <section className="store-search-prompt"><span><SearchIcon aria-hidden="true" /></span><p className="store-kicker">{t("store.searchTab")}</p><h2>{t("store.exploreApps")}</h2><p>{t("store.searchPrompt")}</p></section>}
            </div> : view === "sources" ? <>
              <section className="store-panel"><h2>{t("store.howStoreWorks")}</h2><p>{t("store.sourceWorkflow")}</p></section>
              <div className="store-source-overview">{(sources.sources.length ? sources.sources : [LINUX_RUNTIME_ALPHA_SOURCE]).map((source) => <section className="store-panel" key={source.id}>
                <div className="store-panel__head"><h3>{source.name}</h3><span className="store-panel__tags"><SourceKindTag kind={storeSourceKind(source)} /><span className="store-tag">{!source.enabled ? t("store.sourceDisabled") : states[source.id]?.status === "error" ? t("store.sourceFailed") : states[source.id]?.status === "ready" ? t("store.appCount", { count: states[source.id]?.apps.length ?? 0 }) : <LoadingStatus className="loading-status--inline" label={t("store.loading")} />}</span></span></div>
                <p className="store-source-url">{source.id === LINUX_RUNTIME_ALPHA_SOURCE.id ? t("store.builtinAlphaCatalog") : source.url}</p>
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
              onCategory={selectCategory}
              onBrowseAll={browseAll}
              onCollections={() => showOverview("categories")}
              onManageThemes={() => open("/settings/display/themes")}
              onFeatureTarget={runFeatureTarget}
            /> : view === "library" ? <div className="store-library-view">
              <StoreInstallingApps items={installingApps} onDetails={openDetails} />
              {customZipBanner}
              {customError && !customZip ? <p className="store-source-error" role="alert">{customError}</p> : null}
              {catalog.status === "loading" ? <div className="store-skeleton" role="status" aria-label={t("store.loading")}><div /><div /></div>
                : libraryEntries.length === 0 && installingApps.length === 0 ? <section className="store-empty"><span className="store-empty__logo" aria-hidden="true"><AppIcon app={{ id: "store", title: t("store.title"), system: true }} /></span><h2>{query.trim() ? t("store.empty") : t("store.noInstalled")}</h2><p>{query.trim() ? t("store.emptyHelp") : t("store.noInstalledHelp")}</p><Button variant="primary" onClick={browseAll}>{t("store.allApps")}</Button></section>
                : libraryEntries.length > 0 ? <div className="store-app-list-grid store-installed-grid">{libraryEntries.map(({ app, entry }) => <StoreAppListCard key={app.id} entry={entry ?? installedFallback(app)} app={app} onDetails={openDetails} />)}</div> : null}
            </div> : view === "activity" ? <div className="store-install-activity">
              <StoreInstallingApps items={installingApps} onDetails={openDetails} />
              <StoreInstallLog operations={catalog.history} entries={allEntries} onDetails={openDetails} />
            </div> : <div className="store-catalog">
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
                    <div className="store-app-list-grid">{group.entries.map((entry) => <StoreAppListCard key={entryKey(entry)} entry={entry} app={installed(entry)} onDetails={openDetails} />)}</div>
                  </section>)}
                </div>}
            </div>}
            {view !== "library" && view !== "activity" && sources.sources.length > 0 && !loading && allEntries.length === 0 && failing.length === 0 ? <section className="store-empty"><h2>{t("store.empty")}</h2><p>{t("store.emptyHelp")}</p></section> : null}
          </>}
      </AppNavLayout>

      {systemPrompt ? (() => {
        const unsigned = isUnverifiedSystemEntry(systemPrompt.entry);
        return <RumahlModal open kind="alert" onClose={() => setSystemPrompt(null)} title={unsigned ? t("store.systemUnsignedTitle") : t(systemPrompt.entry.system === "service" ? "store.systemServiceTitle" : "store.systemAppTitle")} description={unsigned ? t("store.systemUnsignedHelp", { title: systemPrompt.entry.title }) : t("store.systemHelp", { title: systemPrompt.entry.title })} application={t("store.brandName")} closeLabel={t("store.systemCancel")}><div className="store-certificate">
          <p className="store-certificate__warning">{unsigned ? t("store.systemUnsignedWarning") : t("store.systemWarning")}</p>
          <div className="store-certificate__actions">
            <Button variant="secondary" onClick={() => setSystemPrompt(null)}>{t("store.systemCancel")}</Button>
            <Button variant={unsigned ? "danger" : "primary"} onClick={() => void confirmSystemInstall()}>{unsigned ? t("store.systemUnsignedInstall") : t("store.systemInstall")}</Button>
          </div>
        </div></RumahlModal>;
      })() : null}

      {distributionPrompt ? (() => {
        const prompt = distributionPrompt;
        const entry = prompt.entry;
        const distribution = entry.distribution;
        const typeLabel = distribution?.type === "bundled"
          ? t("store.distributionBundled")
          : distribution?.type === "upstream"
            ? t("store.distributionUpstream")
            : t("store.distributionExternal");
        const source = distribution?.source ?? entry.sourceUrl ?? entry.packageUrl;
        return <RumahlModal open kind="alert" onClose={() => setDistributionPrompt(null)} title={t("store.alphaTitle", { title: entry.title })} description={t("store.alphaDialogHelp", { title: entry.title })} application={t("store.brandName")} closeLabel={t("store.close")}>
          <div className="store-certificate">
            <dl>
              <div><dt>{t("store.developer")}</dt><dd>{entry.developer ?? publisherLabel(entry)}</dd></div>
              <div><dt>{t("store.maintainedBy")}</dt><dd>{entry.maintainer ?? entry.sourceName}</dd></div>
              <div><dt>{t("store.license")}</dt><dd>{entry.license ?? "—"}</dd></div>
              <div><dt>{t("store.distribution")}</dt><dd>{typeLabel}</dd></div>
              {distribution?.package ? <div><dt>{t("store.upstreamPackage")}</dt><dd><code>{distribution.package}</code></dd></div> : null}
              <div><dt>{t("store.downloadSource")}</dt><dd><a href={source} target="_blank" rel="noreferrer">{new URL(source).host} ↗</a></dd></div>
              {distribution?.terms ? <div><dt>{t("store.terms")}</dt><dd><a href={distribution.terms} target="_blank" rel="noreferrer">{t("store.openTerms")} ↗</a></dd></div> : null}
            </dl>
            <p className="store-certificate__warning">{prompt.installable ? t("store.upstreamInstallHelp") : distribution?.type === "upstream" ? t("store.upstreamInstallPending") : t("store.bundledInstallPending")}</p>
            <div className="store-certificate__actions">
              <Button variant="secondary" onClick={() => setDistributionPrompt(null)}>{t("store.close")}</Button>
              {prompt.installable
                ? <Button variant="primary" onClick={() => { setDistributionPrompt(null); void runInstall(entry, prompt.release, false); }}>{t("store.upstreamInstall")}</Button>
                : <a className="store-link-button" href={source} target="_blank" rel="noreferrer" onClick={() => setDistributionPrompt(null)}>{t("store.openSource")} ↗</a>}
            </div>
          </div>
        </RumahlModal>;
      })() : null}

      {customZip ? <RumahlModal open kind="alert" onClose={closeCustomZip} title={t("store.customTitle")} description={t("store.customHelp")} application={t("store.brandName")} closeLabel={t("store.systemCancel")}><div className="store-certificate">
        <p className="store-certificate__warning">{t("store.customWarning")}</p>
        {!customZip.signed ? <p className="store-certificate__warning">{t("store.customUnsigned")}</p> : null}
        <dl>
          <div><dt>{t("store.labelVersion")}</dt><dd>{customZip.title} · {customZip.version}</dd></div>
          <div><dt>{t("store.labelAppId")}</dt><dd><code>{customZip.appId}</code></dd></div>
          <div><dt>{t("store.customFiles")}</dt><dd>{t("store.customFileCount", { count: customZip.fileCount })}</dd></div>
        </dl>
        <label className="store-custom-consent">
          <input type="checkbox" checked={customAccepted} disabled={customInstalling} onChange={(event) => setCustomAccepted(event.target.checked)} />
          <span>{t("store.customAccept")}</span>
        </label>
        {customInstalling ? <PackageInstallProgress appId={customZip.appId} status={currentOperation?.state === "running"
          ? { stage: "operation", operationStage: currentOperation.stage, operationDetail: currentOperation.detail }
          : { stage: "submitting" }} /> : null}
        {customError ? <p className="store-source-error" role="alert">{customError}</p> : null}
        <div className="store-certificate__actions">
          <Button variant="secondary" disabled={customInstalling} onClick={closeCustomZip}>{t("store.systemCancel")}</Button>
          <Button variant="danger" loading={customInstalling} disabled={!customAccepted || Boolean(installing) || customInstalling || !live || Boolean(live.demo)} onClick={() => void installCustomZip()}>{t("store.customInstall")}</Button>
        </div>
      </div></RumahlModal> : null}

      {componentPrompt ? (() => {
        const required = componentPrompt.required;
        const component = required.component ? allEntries.find((entry) => entry.id === required.component) : undefined;
        return <RumahlModal open kind="alert" onClose={() => setComponentPrompt(null)} title={t("store.componentRequiredTitle")} description={t("store.componentRequiredHelp", { title: componentPrompt.entry.title })} application={t("store.brandName")} closeLabel={t("store.systemCancel")}><div className="store-component">
          <div className="store-component__head">
            <AppArtwork id={component?.id ?? required.capability} title={component?.title ?? required.component ?? required.capability} iconUrl={component?.iconUrl} large />
            <div className="store-component__copy">
              <strong>{component?.title ?? required.component ?? required.capability}</strong>
              <span>{component ? `${component.system === "service" ? t("store.systemServiceTitle") : t("store.systemAppTitle")} · ${component.sourceName}` : t("store.componentUnknown")}</span>
            </div>
          </div>
          {component ? <p>{component.summary}</p> : null}
          {required.minVersion ? <p className="store-component__note">{t("store.componentMinVersion", { version: required.minVersion })}</p> : null}
          <p className="store-component__note">{t("store.componentNote")}</p>
          <div className="store-component__actions">
            <Button variant="secondary" onClick={() => setComponentPrompt(null)}>{t("store.systemCancel")}</Button>
            <Button variant="primary" disabled={!component} onClick={() => void confirmComponent()}>{t("store.componentInstallContinue")}</Button>
          </div>
        </div></RumahlModal>;
      })() : null}

      {uninstallPrompt ? <RumahlModal open kind="alert" onClose={() => { if (!uninstalling) setUninstallPrompt(null); }} title={t("store.uninstallTitle", { title: uninstallPrompt.title })} description={t("store.uninstallHelp")} application={t("store.brandName")} closeLabel={t("store.uninstallCancel")}><div className="store-certificate">
        {uninstallDependents.length ? <>
          <p>{t("settings.appUninstallDependents")}</p>
          <ul>{uninstallDependents.map((dependent) => <li key={dependent.installationId}>{dependent.title} <code>{dependent.id}</code></li>)}</ul>
        </> : null}
        {error ? <p className="store-source-error" role="alert">{error}</p> : null}
        <div className="store-certificate__actions">
          <Button variant="secondary" disabled={uninstalling} onClick={() => setUninstallPrompt(null)}>{t("store.uninstallCancel")}</Button>
          <Button variant="danger" loading={uninstalling} onClick={() => void confirmUninstall()}>{t("store.uninstallConfirm")}</Button>
        </div>
      </div></RumahlModal> : null}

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
      {fullAccessPrompt ? <RumahlModal open kind="alert" onClose={() => setFullAccessPrompt(null)} title={t("store.fullAccessTitle")} description={t("store.fullAccessWarning", { title: fullAccessPrompt.entry.title })} application={t("store.brandName")} closeLabel={t("store.fullAccessCancel")}>
        <div className="store-full-access">
          <p className="store-full-access__liability">{t("store.fullAccessLiability")}</p>
          <div className="store-certificate__actions">
            <Button variant="secondary" onClick={() => setFullAccessPrompt(null)}>{t("store.fullAccessCancel")}</Button>
            <Button variant="danger" onClick={confirmFullAccess}>{t("store.fullAccessAccept")}</Button>
          </div>
        </div>
      </RumahlModal> : null}
    </main>
  </>;
}
