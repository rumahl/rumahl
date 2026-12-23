import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Button, RumahlCheckbox, RumahlMark } from "@rumahl/ui/components";
import { useI18n } from "../../i18n";
import { useShellApps } from "../../apps/useShellApps";
import { useAppCatalog } from "../../apps/AppCatalog";
import { permissionLabel } from "../../apps/permissions";
import { FileArtwork, FolderArtwork, LinkIcon, PencilIcon } from "./icons";
import type { Item } from "./types";

function formatMode(mode: number): string {
  return [6, 3, 0].map((shift) => ["r", "w", "x"].map((char, bit) => ((mode >> shift) & (4 >> bit)) ? char : "-").join("")).join("");
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes.toLocaleString()} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = units[0]!;
  for (let index = 1; index < units.length && value >= 1024; index += 1) {
    value /= 1024;
    unit = units[index]!;
  }
  return `${value >= 10 ? Math.round(value) : value.toFixed(1)} ${unit}`;
}

function clampDialogPosition(x: number, y: number, width: number, height: number) {
  const pad = 8;
  if (typeof window === "undefined") return { x, y };
  const visibleHeight = Math.min(height, Math.max(120, window.innerHeight - pad * 2));
  const maxX = Math.max(pad, window.innerWidth - width - pad);
  const maxY = Math.max(pad, window.innerHeight - visibleHeight - pad);
  return {
    x: Math.max(pad, Math.min(maxX, x)),
    y: Math.max(pad, Math.min(maxY, y)),
  };
}

interface DetailRow {
  label: string;
  value?: string;
  node?: ReactNode;
  wide?: boolean;
}

/** Rich metadata for any Files entry: file, folder, app shortcut or app folder.
 *  The panel is modeless so another OS window can be focused while it stays open,
 *  and its title bar drags it around the work area. */
export function DetailsDialog({ item, location, writable, onClose, onSavePermissions }: {
  item: Item;
  location: string;
  writable: boolean;
  onClose: () => void;
  onSavePermissions?: ((mode: number) => Promise<boolean>) | undefined;
}) {
  const { t, locale } = useI18n();
  const titleId = useId();
  const descriptionId = useId();
  const panelRef = useRef<HTMLElement>(null);
  const dragCleanup = useRef<(() => void) | null>(null);
  const [position, setPosition] = useState<{ x: number; y: number } | null>(null);
  const [dragging, setDragging] = useState(false);
  const [editingPermissions, setEditingPermissions] = useState(false);
  const [draftMode, setDraftMode] = useState(item.mode ?? 0);
  const [savingPermissions, setSavingPermissions] = useState(false);
  const [permissionsFailed, setPermissionsFailed] = useState(false);
  const apps = useShellApps();
  const catalog = useAppCatalog();
  const app = (item.appPath ? apps.find((entry) => entry.path === item.appPath) : undefined)
    ?? (item.key.startsWith("app:") ? apps.find((entry) => `app:${entry.id}` === item.key) : undefined);
  const appId = app?.id ?? (item.appPath?.match(/^\/app\/([^/?]+)/)?.[1]) ?? (item.app ? item.name : undefined);
  const installed = appId ? catalog.apps.find((entry) => entry.id === appId) : undefined;
  const preview = appId ? catalog.preview.find((entry) => entry.id === appId) : undefined;
  const isApp = Boolean(item.appPath || item.app || appId);
  const isAppFolder = item.appFolder === true;
  const itemName = item.label ?? item.name;
  const type = isAppFolder ? t("files.details.appFolder")
    : isApp ? (item.appPath ? t("files.details.appShortcut") : t("files.app"))
      : item.link ? t("files.link")
        : item.directory ? t("files.folder") : t("files.file");
  const date = (timestamp: number | undefined) => {
    if (!timestamp) return t("files.details.unknown");
    try {
      return new Date(timestamp * 1000).toLocaleString(locale, { dateStyle: "medium", timeStyle: "short" });
    } catch {
      return new Date(timestamp * 1000).toLocaleString();
    }
  };
  const accessLabel = writable ? t("files.details.readWrite") : t("files.details.readOnly");
  const permissionMode = item.mode !== undefined ? formatMode(item.mode) : null;
  const canEditPermissions = Boolean(onSavePermissions) && writable && typeof item.mode === "number"
    && !item.link && !isApp && !isAppFolder;
  const permissionGroups = [
    { key: "owner", shift: 6, label: t("files.permissions.owner") },
    { key: "group", shift: 3, label: t("files.permissions.group") },
    { key: "others", shift: 0, label: t("files.permissions.others") },
  ] as const;
  const permissionBits = [
    { bit: 2, label: t("files.permissions.read") },
    { bit: 1, label: t("files.permissions.write") },
    { bit: 0, label: t("files.permissions.execute") },
  ] as const;

  const measureAndClamp = useCallback((keepPosition: boolean) => {
    const panel = panelRef.current;
    if (!panel || typeof window === "undefined") return;
    const rect = panel.getBoundingClientRect();
    const width = rect.width || panel.offsetWidth || Math.min(540, window.innerWidth - 24);
    const height = rect.height || panel.offsetHeight || Math.min(640, window.innerHeight - 24);
    setPosition(current => {
      if (keepPosition && current) return clampDialogPosition(current.x, current.y, width, height);
      const owner = document.querySelector(".shell-window")?.getBoundingClientRect();
      const hasOwner = owner && owner.width > 0 && owner.height > 0;
      const x = hasOwner ? owner.left + (owner.width - width) / 2 : (window.innerWidth - width) / 2;
      const y = hasOwner ? owner.top + (owner.height - height) / 2 : (window.innerHeight - Math.min(height, window.innerHeight - 24)) / 2;
      return clampDialogPosition(x, y, width, height);
    });
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      if (document.querySelector("dialog[open]")) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  useLayoutEffect(() => {
    measureAndClamp(false);
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panelRef.current?.focus({ preventScroll: true });
    const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => measureAndClamp(true)) : null;
    if (observer && panelRef.current) observer.observe(panelRef.current);
    const onResize = () => measureAndClamp(true);
    window.addEventListener("resize", onResize);
    return () => {
      observer?.disconnect();
      window.removeEventListener("resize", onResize);
      dragCleanup.current?.();
      dragCleanup.current = null;
      if (previous?.isConnected) previous.focus({ preventScroll: true });
    };
  }, [measureAndClamp]);

  const beginDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (event.button !== 0 || (event.target as Element).closest("button, input, select, textarea, a, label")) return;
    const panel = panelRef.current;
    if (!panel) return;
    const rect = panel.getBoundingClientRect();
    const width = rect.width || panel.offsetWidth || 540;
    const height = rect.height || panel.offsetHeight || 600;
    const offsetX = event.clientX - rect.left;
    const offsetY = event.clientY - rect.top;
    event.preventDefault();
    dragCleanup.current?.();
    setDragging(true);
    const move = (pointer: PointerEvent) => {
      if (pointer.pointerId !== event.pointerId) return;
      setPosition(clampDialogPosition(pointer.clientX - offsetX, pointer.clientY - offsetY, width, height));
    };
    const end = (pointer: PointerEvent) => {
      if (pointer.pointerId !== event.pointerId) return;
      dragCleanup.current?.();
      dragCleanup.current = null;
      setDragging(false);
    };
    dragCleanup.current = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  };

  const togglePermission = (shift: number, bit: number) => {
    setDraftMode(current => current ^ (1 << (shift + bit)));
  };
  const savePermissions = async () => {
    if (!onSavePermissions) return;
    setSavingPermissions(true);
    setPermissionsFailed(false);
    const saved = await onSavePermissions(draftMode);
    setSavingPermissions(false);
    if (saved) setEditingPermissions(false);
    else setPermissionsFailed(true);
  };

  const permissionsEditor = <div className="files-permissions-editor">
    <div className="files-permissions-editor__groups">
      {permissionGroups.map((group) => <fieldset key={group.key} className="files-permissions-group">
        <legend>{group.label}</legend>
        {permissionBits.map((option) => <RumahlCheckbox key={option.bit}
          label={option.label}
          checked={(draftMode & (1 << (group.shift + option.bit))) !== 0}
          aria-label={`${group.label} ${option.label}`}
          onChange={() => togglePermission(group.shift, option.bit)} />)}
      </fieldset>)}
    </div>
    {permissionsFailed ? <p className="files-permissions-editor__error" role="alert">{t("files.permissions.failed")}</p> : null}
    <div className="files-permissions-editor__actions">
      <Button size="sm" variant="ghost" disabled={savingPermissions}
        onClick={() => { setEditingPermissions(false); setPermissionsFailed(false); setDraftMode(item.mode ?? 0); }}>
        {t("files.permissions.cancel")}
      </Button>
      <Button size="sm" variant="primary" disabled={savingPermissions} onClick={() => void savePermissions()}>
        {t("files.permissions.save")}
      </Button>
    </div>
  </div>;

  const permissionsInfo = <div className="files-permissions">
    <div className="files-permissions__summary">
      <span className="files-permissions__mode">
        {permissionMode ? <code>{permissionMode}</code> : null}
        <span>{accessLabel}</span>
      </span>
      {canEditPermissions && !editingPermissions
        ? <button type="button" className="files-permissions__edit"
            onClick={() => { setDraftMode(item.mode ?? 0); setPermissionsFailed(false); setEditingPermissions(true); }}>
            <PencilIcon /><span>{t("files.permissions.edit")}</span>
          </button>
        : null}
    </div>
    {canEditPermissions && editingPermissions ? permissionsEditor : null}
  </div>;

  const appPermissions = installed?.capabilities?.length
    ? <ul className="files-details__permissions">
        {installed.capabilities.map((capability) => <li key={capability}><span>{permissionLabel(t, capability)}</span><code>{capability}</code></li>)}
      </ul>
    : <span>{t("files.details.noPermissions")}</span>;

  const rows: DetailRow[] = isApp ? [
    { label: t("files.details.appId"), value: appId ?? t("files.details.unknown") },
    ...(installed?.version || preview ? [{ label: t("files.details.version"), value: installed?.version ?? "—" }] : []),
    ...(installed?.runtime || app?.runtime ? [{ label: t("files.details.runtime"), value: installed?.runtime ?? app?.runtime ?? "" }] : []),
    { label: t("files.details.permissions"), node: appPermissions, wide: true },
  ] : [
    { label: t("files.details.location"), value: location, wide: true },
    ...(!item.directory ? [{ label: t("files.details.size"), value: formatSize(item.size) }] : []),
    ...(item.directory && item.children !== undefined ? [{ label: t("files.details.items"), value: String(item.children) }] : []),
    { label: t("files.details.created"), value: date(item.created ?? item.modified) },
    { label: t("files.details.opened"), value: date(item.accessed ?? item.modified) },
    { label: t("files.details.modified"), value: date(item.modified) },
    { label: t("files.details.permissions"), node: permissionsInfo, wide: true },
  ];

  const artwork = item.icon
    ? <span className="files-details-hero__app">{item.icon}</span>
    : item.directory
      ? <FolderArtwork className="files-details-hero__folder" count={item.children} />
      : <FileArtwork className="files-details-hero__file" name={item.name} />;

  const panel = <section
    ref={panelRef}
    className={`files-details-window${dragging ? " is-dragging" : ""}`}
    role="dialog"
    aria-modal="false"
    aria-labelledby={titleId}
    aria-describedby={descriptionId}
    tabIndex={-1}
    style={{ left: position?.x ?? 0, top: position?.y ?? 0, visibility: position ? "visible" : "hidden" } as CSSProperties}
    onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); onClose(); } }}
  >
    <header className="files-details-window__titlebar" onPointerDown={beginDrag}>
      <span className="files-details-window__identity"><RumahlMark /><span>{t("files.title")}</span></span>
      <h2 id={titleId} className="files-details-window__heading">{t("files.details")}</h2>
      <span className="files-details-window__grip" aria-hidden="true" />
      <button type="button" className="files-details-window__close" aria-label={t("files.close")} onClick={onClose}>
        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="m5 5 6 6m0-6-6 6" /></svg>
      </button>
    </header>
    <div className="files-details-window__body">
      <div className="files-details-hero">
        <span className="files-details-hero__art" aria-hidden="true">
          {artwork}
          {item.link ? <span className="files-details-hero__link"><LinkIcon /></span> : null}
        </span>
        <div className="files-details-hero__copy">
          <strong id={descriptionId} className="files-details-hero__name">{itemName}</strong>
          <div className="files-details-hero__meta">
            <span className="files-details-hero__type">{type}</span>
            <span className="files-details-hero__location">{location}</span>
          </div>
        </div>
      </div>
      <dl className="files-details">
        {rows.map((row) => <div key={row.label} className={`files-details__row${row.wide ? " files-details__row--wide" : ""}`}>
          <dt>{row.label}</dt>
          <dd>{row.node ?? row.value ?? t("files.details.unknown")}</dd>
        </div>)}
      </dl>
    </div>
    <footer className="files-details-window__actions">
      <Button size="sm" variant="ghost" onClick={onClose}>{t("files.close")}</Button>
    </footer>
  </section>;

  if (typeof document === "undefined") return panel;
  const host = document.querySelector(".shell") ?? document.body;
  return createPortal(panel, host);
}
