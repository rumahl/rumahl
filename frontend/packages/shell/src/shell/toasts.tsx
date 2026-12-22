import { forwardRef, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type FocusEvent } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion, useIsPresent } from "motion/react";
import defaultAppIcon from "../apps/default-icons/default-app.svg";
import { AppIcon } from "../apps/AppTile";
import { useShellApps } from "../apps/useShellApps";
import { useI18n } from "../i18n";

export type ToastVariant = "success" | "warning" | "info" | "normal" | "error" | "loading";
export type ToastPosition = "top-left" | "top-center" | "top-right" | "bottom-left" | "bottom-center" | "bottom-right";

export interface ToastButton {
  label: string;
  onClick?: () => void;
  variant?: "primary" | "default";
}
export interface ToastSource {
  appId: string;
  appTitle: string;
  icon?: string | undefined;
}

export interface ToastOptions {
  title?: string | undefined;
  message: string;
  /** Extra secondary copy below the message, used by app notifications. */
  description?: string | undefined;
  variant?: ToastVariant | undefined;
  /** Milliseconds before auto-dismiss; `null` keeps it persistent. */
  duration?: number | null | undefined;
  /** Up to two action buttons. */
  buttons?: ToastButton[] | undefined;
  /** Provide an id to update/recall the same toast later. */
  id?: string | undefined;
  meta?: string | undefined;
  image?: string | undefined;
  progress?: number | undefined;
  /** Native app identity; the app icon is always shown before the status. */
  source?: ToastSource | undefined;
  /** Urgent notification: persistent, high-contrast and announced as an alert. */
  emergency?: boolean | undefined;
  /** Runs only when the user explicitly closes or swipes away the banner. */
  onDismiss?: (() => void) | undefined;
  /** Opens the notification when the title or body is activated. */
  onActivate?: (() => void) | undefined;
}
export interface Toast extends ToastOptions {
  id: string;
  variant: ToastVariant;
  count: number;
  createdAt: number;
  /** Explicit notification ids merged into this group, for selective removal. */
  memberIds?: string[];
}
export interface ToastConfiguration {
  position: ToastPosition;
  /** How many expanded cards are visible at once; stacking is newest first. */
  maxVisible: number;
}

const POSITIONS: readonly ToastPosition[] = [
  "top-left", "top-center", "top-right", "bottom-left", "bottom-center", "bottom-right"
];
const DEFAULT_CONFIG: ToastConfiguration = { position: "top-right", maxVisible: 5 };

let toasts: readonly Toast[] = [];
let config: ToastConfiguration = DEFAULT_CONFIG;
let animationsOn = true;
let counter = 0;
const listeners = new Set<() => void>();
const emit = () => { for (const listener of listeners) listener(); };

/** Enables/disables toast motion (performance mode / reduce animations). */
export function setToastAnimations(value: boolean): void {
  if (animationsOn === value) return;
  animationsOn = value;
  emit();
}

function useToastAnimations(): boolean {
  return useSyncExternalStore(subscribe, () => animationsOn, () => true);
}

function safeImage(value: unknown): string | undefined {
  return typeof value === "string" && value.length <= 2048 &&
    (value.startsWith("https://") || value.startsWith("data:image/"))
    ? value
    : undefined;
}

function safeMeta(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim().slice(0, 64) : undefined;
}

function safeDescription(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() ? value.trim().slice(0, 2048) : undefined;
}

function safeProgress(value: unknown): number | undefined {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(1, Math.max(0, value))
    : undefined;
}

function normalizeButtons(value: ToastButton[] | undefined): ToastButton[] | undefined {
  if (!value?.length) return undefined;
  return value.slice(0, 2).map((button) => ({
    ...button,
    label: String(button.label ?? "").slice(0, 64)
  }));
}

function defaultDuration(variant: ToastVariant, buttons: ToastButton[] | undefined): number | null {
  // Errors, loading and actionable toasts stay until a deliberate dismissal.
  return variant === "error" || variant === "loading" || !!buttons?.length ? null : 5000;
}

/** Shows a toast and returns its id. */
export function showToast(options: ToastOptions): string {
  const emergency = options.emergency === true;
  const variant = options.variant ?? (emergency ? "error" : "normal");
  const buttons = normalizeButtons(options.buttons);
  const duration = options.duration === undefined
    ? (emergency ? null : defaultDuration(variant, buttons))
    : options.duration;
  const id = options.id ?? `toast-${++counter}`;
  const source = options.source &&
    typeof options.source.appId === "string" && options.source.appId.length > 0 && options.source.appId.length <= 255 &&
    typeof options.source.appTitle === "string" && options.source.appTitle.length > 0 && options.source.appTitle.length <= 200
    ? {
        appId: options.source.appId,
        appTitle: options.source.appTitle,
        ...(safeImage(options.source.icon) ? { icon: safeImage(options.source.icon) } : {})
      }
    : undefined;
  const toast: Toast = {
    ...options,
    id,
    variant,
    duration,
    count: 1,
    createdAt: Date.now(),
    emergency,
    ...(source ? { source } : {}),
    ...(buttons ? { buttons } : {}),
    ...(safeMeta(options.meta) ? { meta: safeMeta(options.meta) } : {}),
    ...(safeDescription(options.description) ? { description: safeDescription(options.description) } : {}),
    ...(safeImage(options.image) ? { image: safeImage(options.image) } : {}),
    ...(safeProgress(options.progress) !== undefined ? { progress: safeProgress(options.progress) } : {}),
    memberIds: [id]
  };

  const sameNotification = (candidate: Toast) =>
    candidate.title === toast.title && candidate.message === toast.message &&
    candidate.description === toast.description && candidate.variant === toast.variant &&
    candidate.source?.appId === toast.source?.appId;
  // A repeated explicit id with changed content is an in-place update (for
  // example a loading toast turning into success). The same notification sent
  // again, even with a reused id (OS/portal notification tags do this), is a
  // repeat and joins the group. Unique-id repeats are matched by content and
  // source app as before.
  const existing = toasts.find((entry) => entry.id === id);
  let duplicate: Toast | undefined;
  if (existing) {
    if (sameNotification(existing)) duplicate = existing;
  } else {
    for (let index = toasts.length - 1; index >= 0; index -= 1) {
      const candidate = toasts[index]!;
      if (sameNotification(candidate)) {
        duplicate = candidate;
        break;
      }
    }
  }
  if (duplicate) {
    // Callbacks kept on the toast contract by notification hosts travel with
    // the group so dismissing or opening the merged card handles all copies.
    type NotificationCallbacks = { onDismiss?: () => void; onActivate?: () => void };
    const previous = duplicate as Toast & NotificationCallbacks;
    const incoming = toast as Toast & NotificationCallbacks;
    const chainedDismiss = previous.onDismiss && incoming.onDismiss
      ? () => { previous.onDismiss?.(); incoming.onDismiss?.(); }
      : incoming.onDismiss ?? previous.onDismiss;
    const chainedActivate = previous.onActivate && incoming.onActivate
      ? () => { previous.onActivate?.(); incoming.onActivate?.(); }
      : incoming.onActivate ?? previous.onActivate;
    const members = duplicate.memberIds ?? [duplicate.id];
    const mergedMembers = members.includes(id) ? members : [...members, id].slice(-64);
    const bumped = {
      ...duplicate,
      count: duplicate.count + 1,
      createdAt: duplicate.createdAt,
      duration: duplicate.duration,
      memberIds: [...mergedMembers],
      ...(buttons ? { buttons } : {}),
      ...(source ? { source } : {}),
      ...(toast.image ? { image: toast.image } : {}),
      ...(chainedDismiss ? { onDismiss: chainedDismiss } : {}),
      ...(chainedActivate ? { onActivate: chainedActivate } : {})
    } as Toast;
    toasts = [...toasts.filter((entry) => entry.id !== duplicate.id), bumped];
    emit();
    return duplicate.id;
  }

  toasts = [...toasts.filter((entry) => entry.id !== id), toast];
  emit();
  return id;
}

export function updateToast(id: string, patch: Partial<ToastOptions>): void {
  toasts = toasts.map((entry) => {
    if (entry.id !== id) return entry;
    const next: Toast = {
      ...entry,
      ...patch,
      id,
      variant: patch.variant ?? entry.variant
    };
    // Presence matters: an explicit `undefined` clears an optional field,
    // while leaving the property out keeps the current value.
    if (Object.hasOwn(patch, "buttons")) next.buttons = normalizeButtons(patch.buttons);
    if (Object.hasOwn(patch, "meta")) next.meta = safeMeta(patch.meta);
    if (Object.hasOwn(patch, "description")) next.description = safeDescription(patch.description);
    if (Object.hasOwn(patch, "image")) next.image = safeImage(patch.image);
    if (Object.hasOwn(patch, "progress")) next.progress = safeProgress(patch.progress);
    return next;
  });
  emit();
}

/**
 * Dismisses one toast, or all toasts when called without an id.
 * Background removal of one merged notification occurrence (`force` false and
 * not user-initiated) only shrinks a grouped toast while other source entries
 * remain; explicit UI dismissal and expiry remove the whole group.
 */
export function dismissToast(id?: string, userInitiated = false, force = false): void {
  let dismissed: Toast | undefined;
  if (id === undefined) {
    toasts = [];
  } else {
    const primary = toasts.find((entry) => entry.id === id);
    if (primary) {
      if (!force && !userInitiated && (primary.memberIds?.length ?? 0) > 1) {
        const remaining = primary.memberIds!.filter((member) => member !== id);
        const count = primary.count - 1;
        toasts = count <= 0
          ? toasts.filter((entry) => entry.id !== id)
          : toasts.map((entry) => entry.id === id ? { ...entry, count, memberIds: remaining } : entry);
      } else {
        dismissed = userInitiated ? primary : undefined;
        toasts = toasts.filter((entry) => entry.id !== id);
      }
    } else {
      const group = toasts.find((entry) => entry.memberIds?.includes(id));
      if (group) {
        const remaining = (group.memberIds ?? []).filter((member) => member !== id);
        const count = group.count - 1;
        toasts = count <= 0
          ? toasts.filter((entry) => entry.id !== group.id)
          : toasts.map((entry) => entry.id === group.id ? { ...entry, count, memberIds: remaining } : entry);
      }
    }
  }
  emit();
  dismissed?.onDismiss?.();
}

/** Expires the visible top occurrence; stacked copies activate one by one. */
export function expireToast(id: string): void {
  const entry = toasts.find((candidate) => candidate.id === id);
  if (!entry) return;
  if (entry.count > 1) {
    const members = entry.memberIds ?? [entry.id];
    const remaining = members.length > 1 ? members.slice(0, members.length - 1) : members;
    toasts = toasts.map((candidate) => candidate.id === id
      ? { ...candidate, count: entry.count - 1, createdAt: Date.now(), memberIds: remaining }
      : candidate);
    emit();
    return;
  }
  toasts = toasts.filter((candidate) => candidate.id !== id);
  emit();
}

export function configureToasts(patch: Partial<ToastConfiguration>): ToastConfiguration {
  const position = patch.position && POSITIONS.includes(patch.position) ? patch.position : config.position;
  const maxVisible = typeof patch.maxVisible === "number"
    ? Math.min(5, Math.max(1, Math.round(patch.maxVisible)))
    : config.maxVisible;
  config = { position, maxVisible };
  emit();
  return config;
}

function subscribe(listener: () => void): () => void { listeners.add(listener); return () => { listeners.delete(listener); }; }
function getSnapshot(): readonly Toast[] { return toasts; }
function getConfigSnapshot(): ToastConfiguration { return config; }

/** Current toasts (diagnostics). */
export function getToasts(): readonly Toast[] { return toasts; }
export function useToasts(): readonly Toast[] { return useSyncExternalStore(subscribe, getSnapshot, getSnapshot); }
export function useToastConfig(): ToastConfiguration { return useSyncExternalStore(subscribe, getConfigSnapshot, getConfigSnapshot); }
export interface ToastCallOptions {
  description?: string;
  duration?: number | null;
  id?: string;
  action?: ToastButton;
  secondary?: ToastButton;
  meta?: string;
  image?: string;
  progress?: number;
  source?: ToastSource;
  emergency?: boolean;
}

function call(variant: ToastVariant, title: string, options: ToastCallOptions = {}): string {
  const message = options.description ?? "";
  const buttons: ToastButton[] = [];
  if (options.action) buttons.push({ ...options.action, variant: options.action.variant ?? "primary" });
  if (options.secondary) buttons.push({ ...options.secondary, variant: options.secondary.variant ?? "default" });
  return showToast({
    title,
    message,
    variant,
    ...(options.id ? { id: options.id } : {}),
    ...(options.duration === undefined ? {} : { duration: options.duration }),
    ...(buttons.length ? { buttons } : {}),
    ...(options.meta ? { meta: options.meta } : {}),
    ...(options.image ? { image: options.image } : {}),
    ...(options.progress === undefined ? {} : { progress: options.progress }),
    ...(options.source ? { source: options.source } : {}),
    ...(options.emergency ? { emergency: true } : {})
  });
}

function resolveMessage<T>(value: string | ((input: T) => string), input: T): string {
  return typeof value === "function" ? value(input) : value;
}

/** Ding-compatible convenience API used by the shell, apps and the debug console. */
export const toast = {
  success: (title: string, options?: ToastCallOptions) => call("success", title, options),
  error: (title: string, options?: ToastCallOptions) => call("error", title, options),
  warning: (title: string, options?: ToastCallOptions) => call("warning", title, options),
  info: (title: string, options?: ToastCallOptions) => call("info", title, options),
  loading: (title: string, options?: ToastCallOptions) => call("loading", title, { ...options, duration: null }),
  emergency: (title: string, options?: ToastCallOptions) => call("error", title, { ...options, emergency: true }),
  appNotification: () => {
    const image = `data:image/svg+xml,${encodeURIComponent(
      '<svg xmlns="http://www.w3.org/2000/svg" width="80" height="80"><rect width="80" height="80" fill="#46a0ff"/><circle cx="40" cy="40" r="22" fill="#eaf6ff"/></svg>'
    )}`;
    return showToast({
      title: "Saved",
      message: "Your changes were written.",
      variant: "success",
      meta: "rumahl Notes",
      image,
      source: { appId: "com.rumahl.notes", appTitle: "rumahl Notes" },
      buttons: [
        { label: "Undo", variant: "primary", onClick: () => showToast({ message: "Undo pressed", variant: "info", duration: 3000 }) }
      ]
    });
  },
  update: updateToast,
  dismiss: (id?: string) => dismissToast(id, false, true),
  configure: configureToasts,
  list: getToasts,
  promise: async <T,>(task: Promise<T>, messages: {
    loading: string;
    success: string | ((value: T) => string);
    error: string | ((error: unknown) => string);
  }): Promise<T> => {
    const id = showToast({ title: messages.loading, message: messages.loading, variant: "loading", duration: null });
    try {
      const value = await task;
      const text = resolveMessage(messages.success, value);
      updateToast(id, { title: text, message: text, variant: "success", duration: 5000, progress: undefined });
      return value;
    } catch (error) {
      const text = resolveMessage(messages.error, error);
      updateToast(id, { title: text, message: text, variant: "error", duration: null, progress: undefined });
      throw error;
    }
  }
};

/** Installs the global API so apps, themes and the system can raise toasts. */
export function installToastApi(): void {
  if (typeof window === "undefined") return;
  (window as unknown as { rumahlToast?: unknown }).rumahlToast = {
    ...toast,
    show: showToast
  };
}

function ToastIcon({ toast }: { toast: Toast }) {
  const apps = useShellApps();
  if (toast.source) {
    const app = apps.find((entry) => entry.id === toast.source?.appId);
    return <span className={`toast__app-icon${toast.emergency ? " is-emergency" : ""}`}>
      {app ? <AppIcon app={app} /> : <img src={toast.source.icon ?? defaultAppIcon} alt="" />}
      <i className={`toast__app-status toast__app-status--${toast.variant}`} aria-hidden="true" />
    </span>;
  }
  if (toast.image) return <img className="toast__image" src={toast.image} alt="" />;
  if (toast.variant === "loading") return <span className="toast__spinner" aria-hidden="true" />;
  if (toast.variant === "success") {
    return <svg className="toast__glyph" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle cx="12" cy="12" r="9" pathLength={1} />
      <path d="m7.9 12.4 3 3 5.3-6" pathLength={1} />
    </svg>;
  }
  if (toast.variant === "error") {
    return <svg className="toast__glyph" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <circle cx="12" cy="12" r="9" pathLength={1} />
      <path d="M12 7.5v5.5M12 16.4h.01" pathLength={1} />
    </svg>;
  }
  if (toast.variant === "warning") {
    return <svg className="toast__glyph" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d="M12 3.5 21 20H3Z" pathLength={1} />
      <path d="M12 9.5v4.2M12 17h.01" pathLength={1} />
    </svg>;
  }
  return <svg className="toast__glyph" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
    <circle cx="12" cy="12" r="9" pathLength={1} />
    <path d="M12 10.5V17M12 7.5h.01" pathLength={1} />
  </svg>;
}

function ToastItem({ toast: item, active, hold = false }: { toast: Toast; active: boolean; hold?: boolean }) {
  const { t } = useI18n();
  const [paused, setPaused] = useState(false);
  const held = paused || hold;
  const duration = typeof item.duration === "number" && item.duration > 0 ? item.duration : null;
  const primary = item.title ?? item.message;
  const secondary = item.title && item.message && item.message !== item.title ? item.message : "";
  const closable = item.variant !== "loading" && (item.duration === null || !!item.buttons?.length || !!item.onDismiss);
  useEffect(() => {
    if (duration === null || held || !active) return;
    const timer = setTimeout(() => expireToast(item.id), duration);
    return () => clearTimeout(timer);
  }, [item.id, item.createdAt, duration, held, active]);
  const footerActions = Boolean(item.source && item.buttons?.length);
  const actions = item.buttons?.length ? <div className="toast__actions">
    {item.buttons.map((button, index) => (
      <button key={index} type="button" className={button.variant === "primary" ? "toast__button toast__button--primary" : "toast__button"}
        onClick={() => { button.onClick?.(); dismissToast(item.id, false, true); }}>{button.label}</button>
    ))}
  </div> : null;
  const close = closable
    ? <button type="button" className="toast__close" aria-label={t("notifications.dismissEntry")} onClick={() => dismissToast(item.id, true)}>✕</button>
    : null;
  const eyebrow = item.source || item.emergency
    ? <div className="toast__eyebrow">
        {item.emergency ? <span className="toast__emergency-label">{t("notifications.emergencyLabel")}</span> : null}
        {item.source ? <span className="toast__app-name">{item.source.appTitle}</span> : null}
        {item.meta ? <span className="toast__meta">{item.meta}</span> : null}
      </div>
    : null;
  const activate = () => {
    item.onActivate?.();
    dismissToast(item.id, false, true);
  };
  return <div
    className={`toast toast--${item.variant}${item.source ? " toast--app" : ""}${item.source && item.image ? " toast--media" : ""}${item.emergency ? " toast--emergency" : ""}${held ? " is-paused" : ""}${item.count > 1 ? " is-bumping" : ""}`}
    role={item.emergency ? "alert" : "status"}
    onPointerEnter={() => setPaused(true)}
    onPointerLeave={() => setPaused(false)}
    onFocusCapture={() => setPaused(true)}
    onBlurCapture={() => setPaused(false)}
  >
    <span className="toast__icon" aria-hidden="true">
      <ToastIcon key={item.variant} toast={item} />
    </span>
    <div className="toast__body" key={`${item.variant}|${primary}|${secondary}|${item.description ?? ""}|${item.progress ?? ""}`}>
      <div className="toast__main">
        <div className="toast__copy" role={item.onActivate ? "button" : undefined}
          tabIndex={item.onActivate ? 0 : undefined}
          onClick={item.onActivate ? activate : undefined}
          onKeyDown={item.onActivate ? event => {
            if (event.key !== "Enter" && event.key !== " ") return;
            event.preventDefault();
            activate();
          } : undefined}>
          {eyebrow}
          {item.source && item.image && !item.title ? <span className="toast__media"><img src={item.image} alt="" /></span> : null}
          <div className="toast__head" key={`${item.count}:${item.createdAt}`}>
            <strong className="toast__title">{primary}</strong>
            {!item.source && item.meta ? <span className="toast__meta">{item.meta}</span> : null}
          </div>
          {item.source && item.image && item.title ? <span className="toast__media"><img src={item.image} alt="" /></span> : null}
          {secondary ? <span className="toast__message">{secondary}</span> : null}
          {item.description ? <span className="toast__description">{item.description}</span> : null}
          {item.progress !== undefined ? <span className="toast__meter" aria-hidden="true"><i style={{ width: `${Math.round(item.progress * 100)}%` }} /></span> : null}
        </div>
        {!footerActions ? actions : null}
        {!footerActions ? close : null}
      </div>
      {footerActions ? <div className="toast__footer">
        {actions}
        {close}
      </div> : null}
    </div>
    {active && duration !== null && item.buttons?.length ? <span className="toast__progress" style={{ "--toast-duration": `${duration}ms` } as CSSProperties} aria-hidden="true" /> : null}
  </div>;
}

const MAX_DUPLICATE_LAYERS = 4;
const DUPLICATE_GAP = 8;

const ToastEntry = forwardRef<HTMLDivElement, { item: Toast; index: number; extra: number; animationsOn: boolean; position: ToastPosition }>(function ToastEntry({ item, index, extra, animationsOn: motionOn, position }, ref) {
  const card = useRef<HTMLDivElement>(null);
  const isPresent = useIsPresent();
  const initialIndex = useRef(index);
  const [size, setSize] = useState({ width: 46, height: 46 });
  const [opened, setOpened] = useState(false);
  const [settled, setSettled] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [shedding, setShedding] = useState(false);
  const previousCount = useRef(item.count);
  const [deckMaxHeight, setDeckMaxHeight] = useState(320);
  const totalDupes = item.count > 1 ? item.count - 1 : 0;
  const dupeCount = Math.min(totalDupes, MAX_DUPLICATE_LAYERS);
  const deckCount = Math.min(totalDupes, 64);
  const opensUp = position.startsWith("bottom-");
  const hoverProps = totalDupes > 0 ? {
    onPointerEnter: () => setExpanded(true),
    onPointerLeave: () => setExpanded(false),
    onFocusCapture: () => setExpanded(true),
    onBlurCapture: (event: FocusEvent<HTMLDivElement>) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setExpanded(false);
    }
  } : {};
  const openDelay = 180 + Math.min(initialIndex.current, 3) * 55;
  useEffect(() => {
    if (!motionOn) { setOpened(true); return; }
    // Freeze the opening delay per entry: notifications arriving while this
    // one is opening must not restart its timer.
    const timer = setTimeout(() => setOpened(true), openDelay);
    return () => clearTimeout(timer);
  }, [motionOn, openDelay]);
  useLayoutEffect(() => {
    const element = card.current;
    if (!element) return;
    const measure = () => setSize({
      width: Math.max(44, element.offsetWidth),
      height: Math.max(44, element.offsetHeight)
    });
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(element);
    window.addEventListener("resize", measure);
    return () => { observer?.disconnect(); window.removeEventListener("resize", measure); };
  }, []);
  useEffect(() => {
    if (!motionOn) { setSettled(true); return; }
    const timer = setTimeout(() => setSettled(true), 1400);
    return () => clearTimeout(timer);
  }, [motionOn]);
  useEffect(() => {
    if (item.count < previousCount.current) {
      previousCount.current = item.count;
      setShedding(true);
      const timer = setTimeout(() => setShedding(false), 320);
      return () => clearTimeout(timer);
    }
    previousCount.current = item.count;
    setShedding(false);
  }, [item.count]);
  useLayoutEffect(() => {
    if (!expanded) return;
    const update = () => {
      const rect = card.current?.getBoundingClientRect();
      if (!rect) return;
      const space = opensUp ? rect.top - 16 : window.innerHeight - rect.bottom - 16;
      setDeckMaxHeight(Math.max(size.height + DUPLICATE_GAP, Math.min(560, space)));
    };
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, [expanded, opensUp, size.height]);
  const spring = { type: "spring" as const, stiffness: 340, damping: 27, mass: 0.9 };
  const dupeLayers = Array.from({ length: dupeCount }, (_, position) => position + 1);
  const badge = item.count > 1
    ? <span className="toast-entry__badge" key={item.count} aria-label={`${item.count}`}>
        {item.count > 99 ? "99+" : item.count}
      </span>
    : null;
  const peekLayers = dupeLayers.map((layer) => {
    const scale = Math.max(0.86, 1 - layer * 0.03).toFixed(3);
    const offset = (opensUp ? -1 : 1) * layer * 5;
    return <div key={layer} className="toast-entry__dupe" aria-hidden="true" inert
      style={{
        width: `${size.width}px`,
        height: `${size.height + DUPLICATE_GAP}px`,
        transform: `translateY(${offset}px) scale(${scale})`
      } as CSSProperties}>
      <div className="toast-entry__card"><ToastItem toast={item} active={false} /></div>
    </div>;
  });
  const ghostTop = shedding
    ? <div className="toast-entry__ghost-top" aria-hidden="true" inert
        style={{ width: `${size.width}px`, height: `${size.height}px` }}>
        <div className="toast-entry__card"><ToastItem toast={item} active={false} /></div>
      </div>
    : null;
  const deck = expanded && deckCount > 0
    ? <div className="toast-entry__deck" aria-label={`${item.count}`}
        style={{
          ...(opensUp
            ? { bottom: `${size.height + DUPLICATE_GAP}px` }
            : { top: `${size.height + DUPLICATE_GAP}px` }),
          width: `${size.width + 8}px`,
          maxHeight: `${deckMaxHeight}px`,
          "--toast-card-width": `${size.width}px`
        } as unknown as CSSProperties}>
        {Array.from({ length: deckCount }, (_, copy) => (
          <div key={copy} className="toast-entry__card" aria-hidden="true" inert>
            <ToastItem toast={item} active={false} />
          </div>
        ))}
      </div>
    : null;
  const entryClass = `toast-entry${opened ? " is-open" : ""}${settled ? " is-settled" : ""}${dupeCount > 0 ? " is-stacked" : ""}${expanded ? " is-expanded" : ""}${shedding ? " is-shedding" : ""}${!isPresent ? " is-leaving" : ""}`;
  if (!motionOn) {
    return <div ref={ref} className={`${entryClass} is-static`} {...hoverProps}>
      {extra > 0 ? <div className="toast-stack__ghosts" aria-hidden="true">
        <span key={extra} className="toast-stack__count">+{extra}</span>
      </div> : null}
      {expanded ? deck : peekLayers}
      {ghostTop}
      <div ref={card} className="toast-entry__card"><ToastItem toast={item} active hold={expanded} />{badge}</div>
    </div>;
  }
  return <motion.div
    ref={ref}
    className={entryClass}
    {...hoverProps}
    style={{ transformPerspective: 900 }}
    layout={motionOn ? "position" : false}
    drag={motionOn ? "x" : false}
    dragConstraints={{ left: 0, right: 0 }}
    dragElastic={0.2}
    whileDrag={{ scale: 0.985, opacity: 0.92 }}
    onDragEnd={(_, info) => {
      if (Math.abs(info.offset.x) > 90 || Math.abs(info.velocity.x) > 620) dismissToast(item.id, true);
    }}
    {...(motionOn ? {
      initial: { opacity: 0, y: -70, scale: 0.5, width: 46, height: 46 },
      exit: {
        width: 46,
        height: 46,
        opacity: 0,
        y: -8,
        scale: 0.92,
        transition: {
          width: { duration: 0.34, ease: [0.2, 0.8, 0.2, 1] as const },
          height: { duration: 0.34, ease: [0.2, 0.8, 0.2, 1] as const },
          opacity: { delay: 0.34, duration: 0.22, ease: "easeOut" as const },
          y: { delay: 0.34, duration: 0.22, ease: "easeOut" as const },
          scale: { delay: 0.34, duration: 0.22, ease: "easeOut" as const }
        }
      }
    } : { initial: false })}
    animate={{
      opacity: 1,
      y: 0,
      x: 0,
      scale: 1,
      width: opened ? size.width : 46,
      height: opened ? size.height : 46
    }}
    transition={motionOn ? {
      width: spring,
      height: { duration: 0.3, ease: [0.2, 0.8, 0.2, 1] }
    } : { duration: 0 }}
  >
    {extra > 0 ? <div className="toast-stack__ghosts" aria-hidden="true">
      <span key={extra} className="toast-stack__count">+{extra}</span>
    </div> : null}
    {expanded ? deck : peekLayers}
    {ghostTop}
    <div ref={card} className="toast-entry__card"><ToastItem toast={item} active={opened && isPresent} hold={expanded} />{badge}</div>
  </motion.div>;
});

/** Stackable toast surface. The newest card is nearest the screen corner. */
export function ToastStack() {
  const list = useToasts();
  const configuration = useToastConfig();
  const motionOn = useToastAnimations();
  const [host, setHost] = useState<HTMLElement | null>(null);
  useEffect(() => { setHost(document.body); }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && getToasts().length) {
        dismissToast();
        return;
      }
      if (event.altKey && event.key.toLowerCase() === "t") {
        const close = document.querySelector<HTMLElement>(".toast__close");
        close?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  if (!host) return null;
  const visible = list.slice(-configuration.maxVisible).reverse();
  const extra = list.length - visible.length;
  return createPortal(<div className="toast-stack" data-position={configuration.position} aria-label="Notifications">
    <AnimatePresence initial={false} mode={motionOn ? "popLayout" : "sync"}>
      {visible.map((item, index) => (
        <ToastEntry key={item.id} item={item} index={index} extra={index === visible.length - 1 ? extra : 0} animationsOn={motionOn} position={configuration.position} />
      ))}
    </AnimatePresence>
  </div>, host);
}

// Keep the console API available even if a host effect is interrupted.
if (typeof window !== "undefined") installToastApi();

if (typeof window !== "undefined") {
  const target = window as unknown as { __rumahlDebug?: Record<string, unknown> };
  target.__rumahlDebug = {
    ...(target.__rumahlDebug ?? {}),
    toast: (message?: string) => toast.info(message ?? `Notification ${toasts.length + 1}`),
    toastCount: () => toasts.length,
    demo: () => {
      toast.success("App installed.", { description: "The package is ready to launch." });
      toast.warning("Low disk space.", { description: "Free up storage soon.", action: { label: "Manage", variant: "primary" } });
      toast.info("This one stays until you close it.", { duration: null });
    },
    appNotification: () => toast.appNotification(),
    emergency: () => toast.emergency("Emergency test", {
      description: "This emergency notification stays until dismissed.",
      source: { appId: "com.rumahl.debug", appTitle: "rumahl Debug" }
    })
  };
}
