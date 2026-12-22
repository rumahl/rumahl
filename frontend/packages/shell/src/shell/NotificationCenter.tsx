import { useEffect, useId, useRef, useState } from "react";
import { EmptyState, IconButton } from "@rumahl/ui/components";
import { AppIcon } from "../apps/AppTile";
import { matchRuntimeSubapp, useRuntimeSubapps } from "../apps/runtime-subapps";
import { useShellApps } from "../apps/useShellApps";
import { WindowCloseIcon } from "../icons";
import { useI18n } from "../i18n";
import { MenuDropdown } from "./MenuDropdown";
import { dismissWebNotification, useWebNotifications } from "./notification-inbox";
import { useShell } from "./ShellContext";
import { dismissToast, showToast } from "./toasts";
import { setPwaBadge } from "../pwa";
import { syncNotificationBadges, useAppBadges } from "../app-badges";

type RuntimeNotice = {
  id: string; streamId: string; appId: string; source: string; title: string; body: string;
  desktopEntry: string; createdAt: number;
};

const endpoint = "/api/v1/shell/runtime-notifications";
const toastId = (id: string) => `linux-notification:${id}`;

function isRuntimeNotice(value: unknown): value is RuntimeNotice {
  if (!value || typeof value !== "object") return false;
  const item = value as Partial<RuntimeNotice>;
  return typeof item.id === "string" && /^[a-f0-9-]{36}$/i.test(item.id) &&
    typeof item.streamId === "string" && typeof item.appId === "string" && typeof item.source === "string" &&
    typeof item.title === "string" && typeof item.body === "string" && typeof item.desktopEntry === "string" &&
    typeof item.createdAt === "number" && Number.isSafeInteger(item.createdAt);
}

function Bell() {
  return <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M5 16h14l-2-3V9A5 5 0 0 0 7 9v4l-2 3Zm5 3a2 2 0 0 0 4 0" />
  </svg>;
}

function Chevron() {
  return <svg className="notification-center__chevron" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="m6 9 6 6 6-6" />
  </svg>;
}

export function NotificationCenter({ expanded, onExpandedChange }: { expanded: boolean; onExpandedChange: (value: boolean) => void }) {
  const { t, locale } = useI18n();
  const { live, state, open, dispatch } = useShell();
  const request = live?.request;
  const { owner, inventory } = useRuntimeSubapps();
  const apps = useShellApps();
  const web = useWebNotifications(owner);
  const appBadges = useAppBadges();
  const explicitBadgeTotal = Object.values(appBadges.explicit).reduce((sum, count) => sum + count, 0);
  const [runtime, setRuntime] = useState<readonly RuntimeNotice[]>([]);
  const [failed, setFailed] = useState(false);
  const [openGroups, setOpenGroups] = useState<ReadonlySet<string>>(new Set());
  const panelId = useId();
  const anchor = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLElement>(null);
  const seen = useRef(new Map<string, number>());
  const pending = useRef(new Set<string>());
  const revision = useRef(0);

  function appFor(entry: Pick<RuntimeNotice, "appId"> & Partial<Pick<RuntimeNotice, "desktopEntry" | "source" | "title">>) {
    const children = inventory[entry.appId] ?? [];
    const labels = [entry.source, entry.title]
      .map(value => value?.trim().toLowerCase())
      .filter((value): value is string => Boolean(value));
    const matchingTitles = children.filter(child => {
      const title = child.title.trim().toLowerCase();
      if (!title) return false;
      return labels.some(label => label === title || label.startsWith(`${title} (`));
    });
    const subapp = matchRuntimeSubapp(entry.desktopEntry ?? "", children)
      ?? matchRuntimeSubapp(entry.source ?? "", children)
      ?? (matchingTitles.length === 1 ? matchingTitles[0] : undefined);
    return apps.find(app => subapp ? app.subapp?.parent === entry.appId && app.subapp.id === subapp.id : app.id === entry.appId);
  }
  function focusApp(entry: Pick<RuntimeNotice, "appId"> & Partial<RuntimeNotice>) {
    const app = appFor(entry);
    const windows = state.windows.filter(window => window.streamId && window.streamId === entry.streamId);
    const target = app?.subapp ? windows.find(window => window.runtimeSubappId === app.subapp?.id)
      : windows.find(window => !window.runtimeSubappId) ?? windows[0];
    if (target) {
      dispatch({ type: "focus-window", id: target.id });
      if (target.location) open(target.location);
    } else if (app?.launchable) open(app.path);
  }
  async function handleRuntime(entry: RuntimeNotice, activate: boolean) {
    if (!request || pending.current.has(entry.id)) return;
    pending.current.add(entry.id);
    try {
      const response = await request(`${endpoint}/${entry.id}`, {
        method: "POST", credentials: "same-origin", headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ open: activate })
      });
      if (!response.ok) throw Error("notification");
      revision.current += 1;
      setFailed(false);
      setRuntime(entries => entries.filter(item => item.id !== entry.id));
      dismissToast(toastId(entry.id));
      if (activate) {
        focusApp(entry);
        onExpandedChange(false);
      }
    } catch { setFailed(true); }
    finally { pending.current.delete(entry.id); }
  }
  const announce = useRef<(entry: RuntimeNotice) => void>(() => {});
  announce.current = entry => {
    const app = appFor(entry);
    showToast({
      id: toastId(entry.id), title: entry.title || entry.source, message: entry.body || entry.title || entry.source,
      duration: 6500,
      source: { appId: app?.id ?? entry.appId, appTitle: app?.title ?? (entry.source || entry.appId), icon: app?.icon },
      onActivate: () => { void handleRuntime(entry, true); },
      onDismiss: () => { void handleRuntime(entry, false); },
    });
  };

  useEffect(() => {
    if (!request || live?.demo || !owner) return;
    const controller = new AbortController();
    const seenItems = seen.current;
    seenItems.clear();
    let fetching = false;
    async function refresh() {
      if (fetching || controller.signal.aborted) return;
      fetching = true;
      const started = revision.current;
      try {
        const response = await request!(endpoint, { signal: controller.signal, cache: "no-store" });
        if (!response.ok) return;
        const data = await response.json() as { notifications?: unknown };
        if (controller.signal.aborted || started !== revision.current || !Array.isArray(data.notifications)) return;
        const entries = data.notifications.filter(isRuntimeNotice);
        const ids = new Set(entries.map(entry => entry.id));
        for (const id of seenItems.keys()) if (!ids.has(id)) { seenItems.delete(id); dismissToast(toastId(id)); }
        let announced = 0;
        const ordered = [...entries].sort((a, b) => a.createdAt - b.createdAt);
        for (const entry of ordered) {
          const fresh = seenItems.get(entry.id) !== entry.createdAt && Date.now() - entry.createdAt < 12_000;
          if (!fresh) {
            seenItems.set(entry.id, entry.createdAt);
            continue;
          }
          // Cap one poll's burst, but leave the rest unseen so the next poll
          // still shows them instead of silently dropping notifications.
          if (announced >= 8) continue;
          seenItems.set(entry.id, entry.createdAt);
          announce.current(entry);
          announced += 1;
        }
        setRuntime(entries);
      } catch { /* Keep the last known list while the local connection recovers. */ }
      finally { fetching = false; }
    }
    void refresh();
    const timer = window.setInterval(() => { void refresh(); }, 1800);
    return () => {
      controller.abort();
      window.clearInterval(timer);
      for (const id of seenItems.keys()) dismissToast(toastId(id));
      seenItems.clear();
      setRuntime([]);
    };
  }, [live?.demo, owner, request]);

  useEffect(() => {
    if (!expanded) return;
    panel.current?.querySelector<HTMLButtonElement>("header button")?.focus();
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!anchor.current?.contains(target) && !panel.current?.contains(target)) onExpandedChange(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") { onExpandedChange(false); anchor.current?.focus(); }
    };
    window.addEventListener("pointerdown", outside);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("pointerdown", outside);
      window.removeEventListener("keydown", escape);
    };
  }, [expanded, onExpandedChange]);

  const entries = [
    ...runtime.map(entry => ({ entry, kind: "runtime" as const })),
    ...web.map(entry => ({ entry, kind: "web" as const })),
  ].sort((a, b) => b.entry.createdAt - a.entry.createdAt);
  const groups: Array<{ key: string; entry: (typeof entries)[number]["entry"]; kind: (typeof entries)[number]["kind"]; items: typeof entries; count: number }> = [];
  for (const item of entries) {
    const signature = [item.kind, item.entry.appId, item.entry.source, item.entry.title ?? "", item.entry.body ?? ""].join("\u0001");
    const existing = groups.find(group => group.key === signature);
    if (existing) {
      existing.items.push(item);
      existing.count += 1;
    } else {
      groups.push({ key: signature, entry: item.entry, kind: item.kind, items: [item], count: 1 });
    }
  }
  useEffect(() => {
    if (!owner) return;
    void setPwaBadge(entries.length + explicitBadgeTotal);
  }, [entries.length, explicitBadgeTotal, owner]);
  useEffect(() => {
    if (!owner) return;
    const counts: Record<string, number> = {};
    for (const item of entries) {
      const id = appFor(item.entry)?.id ?? item.entry.appId;
      counts[id] = (counts[id] ?? 0) + 1;
    }
    syncNotificationBadges(counts);
  }, [entries, owner]);
  const format = new Intl.DateTimeFormat(locale, { dateStyle: "short", timeStyle: "short" });
  return <>
    <button ref={anchor} className="topbar__button notification-trigger" type="button" aria-haspopup="dialog"
      aria-expanded={expanded} aria-label={t("notifications.center")}
      onClick={() => onExpandedChange(!expanded)}><Bell />
      {entries.length > 0 ? <span className="notification-trigger__count" aria-hidden="true">{entries.length > 99 ? "99+" : entries.length}</span> : null}
    </button>
    <MenuDropdown anchor={anchor} open={expanded} align="right" role="presentation" className="notification-dropdown">
      <section ref={panel} className="notification-center" role="dialog" aria-label={t("notifications.center")}>
        <header className="notification-center__header">
          <div className="notification-center__heading">
            <span className="notification-center__heading-icon" aria-hidden="true"><Bell /></span>
            <h2>{t("notifications.center")}</h2>
            {entries.length > 0 ? <span className="notification-center__total" aria-hidden="true">{entries.length > 99 ? "99+" : entries.length}</span> : null}
          </div>
          <IconButton variant="ghost" size="sm" label={t("notifications.closeCenter")}
            onClick={() => { onExpandedChange(false); anchor.current?.focus(); }}><WindowCloseIcon /></IconButton>
        </header>
        {failed ? <p className="notification-center__error" role="status">{t("notifications.unavailable")}</p> : null}
        {groups.length ? <ul className="notification-center__list">
          {groups.map((group, index) => {
            const { entry, items, count } = group;
            const app = appFor(entry);
            const stacked = count > 1;
            const isOpen = stacked && openGroups.has(group.key);
            const stackId = `${panelId}-stack-${index}`;
            const toggleGroup = () => setOpenGroups(previous => {
              const next = new Set(previous);
              if (next.has(group.key)) next.delete(group.key);
              else next.add(group.key);
              return next;
            });
            const actItem = (item: (typeof items)[number], activate: boolean) => {
              if (item.kind === "runtime") { void handleRuntime(item.entry, activate); return; }
              if (owner) dismissWebNotification(owner, item.entry.id);
              dismissToast(item.entry.id);
              if (activate) { focusApp(item.entry); onExpandedChange(false); }
            };
            const dismissGroup = () => {
              for (const item of items) actItem(item, false);
            };
            const toggleLabel = t(isOpen ? "notifications.closeStack" : "notifications.openStack");
            return <li key={group.key}
              className={`notification-center__item${stacked ? " is-stacked" : ""}${isOpen ? " is-open" : ""}`}
              data-count={stacked ? count : undefined}>
              <button type="button" className="notification-center__entry"
                aria-expanded={stacked ? isOpen : undefined} aria-controls={stacked && isOpen ? stackId : undefined}
                aria-label={stacked ? toggleLabel : undefined}
                onClick={() => { if (stacked) toggleGroup(); else actItem(items[0]!, true); }}>
                <span className="notification-center__icon" aria-hidden="true">{app ? <AppIcon app={app} /> : <Bell />}</span>
                <span className="notification-center__copy">
                  <span className="notification-center__meta">{app?.title ?? (entry.source || entry.appId)} · {format.format(entry.createdAt)}</span>
                  {stacked && isOpen
                    ? <strong className="notification-center__title">{t("notifications.stackSummary", { count })}</strong>
                    : <>
                        {entry.title ? <strong className="notification-center__title">{entry.title}</strong> : null}
                        {entry.body ? <span className="notification-center__body">{entry.body}</span> : null}
                      </>}
                </span>
                {stacked ? <span className="notification-center__stack-control" aria-hidden="true">
                  <span>{count > 99 ? "99+" : count}</span><Chevron />
                </span> : null}
              </button>
              <IconButton variant="ghost" size="sm" className="notification-center__dismiss"
                label={t("notifications.dismissEntry")} onClick={dismissGroup}><WindowCloseIcon /></IconButton>
              {isOpen ? <div id={stackId} className="notification-center__stack-items">
                {items.map((item, itemIndex) => {
                  const olderEntry = item.entry;
                  return <div key={`${olderEntry.id}:${itemIndex}`} className="notification-center__stack-item">
                    <button type="button" className="notification-center__stack-entry" onClick={() => actItem(item, true)}>
                      <span className="notification-center__stack-time">{format.format(olderEntry.createdAt)}</span>
                      {olderEntry.title ? <strong className="notification-center__title">{olderEntry.title}</strong> : null}
                      {olderEntry.body ? <span className="notification-center__body">{olderEntry.body}</span> : null}
                    </button>
                    <IconButton variant="ghost" size="xs" className="notification-center__dismiss"
                      label={t("notifications.dismissEntry")} onClick={() => actItem(item, false)}><WindowCloseIcon /></IconButton>
                  </div>;
                })}
              </div> : null}
            </li>;
          })}
        </ul> : <EmptyState className="notification-center__empty" title={t("notifications.empty")} icon={<Bell />} />}
      </section>
    </MenuDropdown>
  </>;
}
