import { TerminalSettings } from "../apps/terminal/TerminalSettings";
import { findFirstPartyApp } from "../apps/registry";
import { firstPartyAppDetails } from "../apps/first-party-details";
import { AiBadge, AppInfoBox } from "../apps/AppDetails";
import { pinRuntimeSubapp, useRuntimeSubapps } from "../apps/runtime-subapps";
import { AccountMenu } from "../shell/AccountMenu";
import { useAccount } from "../preferences/AccountProfile";
import { featureReady, useFeatures } from "../features/ShellFeatures";
import { AppIcon } from "../apps/AppTile";
import { CATALOG_REFRESH_EVENT, useAppCatalog } from "../apps/AppCatalog";
import {
  controlAppRuntime, fetchAppGrantState, fetchAppRuntime, formatAppActionError, issueAppGrant, revokeAppGrant,
  uninstallApp, updateAppLifecycle, type AppGrantState, type AppLifecycle, type AppRuntime, type AppRuntimeUsage, type InstalledApp
} from "../apps/client";
import { appCategory } from "../apps/taxonomy";
import { AppLogsPanel } from "../apps/AppLogsDialog";
import { AppEnvironmentEditor } from "../apps/AppEnvironmentEditor";
import { AppManifestSettings } from "../apps/AppSettings";
import { AppPorts } from "../apps/AppPorts";
import { AppMemory } from "../apps/AppMemory";
import { AppStorage } from "../apps/AppStorage";
import { AppDataBrowser } from "../apps/AppDataBrowser";
import { AppImageEnvironmentView } from "../apps/AppImageEnvironmentView";
import { AppServerNetwork } from "../apps/AppServerNetwork";
import { isResourceScopedPermission, permissionDescription, permissionLabel } from "../apps/permissions";
import { compareVersions } from "../apps/updates";
import { fetchSystemInfo, useSystemInfo, type SystemSensors } from "../system-info";
import { shellAppTitle, useShellApps, type ShellApp } from "../apps/useShellApps";
import { SettingsMenuIcon, SettingsNavContext } from "../components/settings-nav";
import { useOsModePolicy } from "../preferences/OsMode";
import { setAppStatusIndicators, useAppStatusIndicators } from "../preferences/app-status-indicators";
import { setAppEnabled, useDisabledApps } from "../preferences/disabled-apps";
import { ClientSettingsPage } from "./DeviceSettings";
import { MobileSettings } from "./MobileSettings";
import { StoreSettings } from "./StoreSettings";
import { themes } from "@rumahl/ui/themes";
import { useTheme } from "@rumahl/ui";
import { EmptyState, GroupContainer, GroupRow, RumahlSearchField, RumahlSwitch, RumahlTooltip } from "@rumahl/ui/components";
import { Fragment, useEffect, useId, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { useShellPreferences } from "../preferences/ShellPreferences";
import { FullscreenChromeSettings } from "../preferences/FullscreenChromeSettings";
import { Navigate, useLocation, useParams, useRoutes } from "react-router";
import { DisplayOverview, DisplaySettings, displayOverviewRows } from "./DisplaySettings";
import { DockGlyph, DockSettings } from "./DockSettings";
import { WallpaperSettings } from "./WallpaperSettings";
import { ThemeManager } from "./ThemeManager";
import { ThemeSettings } from "./ThemeSettings";
import { AdminAuditSettings, AdminUserDetailSettings, AdminUsersSettings, isAdministrator } from "./AdminSettings";
import { AccountSessionsSettings, AdminSessionsSettings } from "./SessionsSettings";
import { AdminGroupsSettings, AdminPoliciesSettings } from "./AdminPolicies";
import { HardwareSettings, SystemSettings } from "./SystemSettings";
import { NetworkSettings } from "./NetworkSettings";
import { StorageSettings } from "./StorageSettings";
import { UpdatesSettings } from "./UpdatesSettings";
import { ReleaseSettings } from "./ReleaseSettings";
import { OsModeSettings } from "./OsModeSettings";
import { RumahlMark } from "../components/RumahlMark";
import { SettingsHeading } from "../components/SettingsHeading";
import { formatNumber, ResourceMetricCard } from "../components/ResourceCharts";
import { LoadingStatus } from "../components/LoadingStatus";
import { Button, ButtonLink } from "../components/Button";
import { SearchIcon, HomeIcon, DesktopIcon, GridIcon, PulseIcon, ShieldIcon, InfoIcon, DocumentIcon, ExternalLinkIcon, PhoneIcon, PlayIcon, StopIcon, RefreshIcon, StoreIcon, UserIcon, WindowCloseIcon } from "../icons";
import { useI18n } from "../i18n";
import { ShellLink } from "../routing/ShellLink";
import { UnavailablePage } from "./UnavailablePage";
import { AccessibilitySettings } from "./AccessibilitySettings";
import { useShell } from "../shell/ShellContext";
import { osName } from "../system-labels";

const WEBSITE_URL = "https://rumahl.dev";
const SOURCE_URL = "https://github.com/rumahl/rumahl";
const APACHE_URL = "https://www.apache.org/licenses/LICENSE-2.0";
const MOTION_URL = "https://motion.dev";
const REACT_URL = "https://react.dev";
const ROUTER_URL = "https://reactrouter.com";

function clampNavWidth(value: number): number {
  return Math.min(420, Math.max(150, Math.round(value)));
}

export function SettingsPage() {
  const { t } = useI18n();
  const { pathname } = useLocation();
  const preferences = useShellPreferences();
  const { theme } = useTheme();
  const { snapshot, live, mode } = useShell();
  const admin = isAdministrator(snapshot.user.role);
  const { data: systemData } = useSystemInfo(live?.request);
  const storageAlert = systemData?.system.storage.level === "error" ? "error" as const
    : systemData?.system.storage.level === "warning" ? "warning" as const
      : undefined;
  const contentsRef = useRef<HTMLDivElement>(null);
  const [navWidth, setNavWidth] = useState<number | null>(null);
  const [resizing, setResizing] = useState(false);
  const [navOverlayOpen, setNavOverlayOpen] = useState(false);
  const stopResize = useRef<(() => void) | null>(null);
  useEffect(() => {
    try {
      const stored = Number(localStorage.getItem("rumahl.settings.sidenav-width"));
      if (Number.isFinite(stored) && stored > 0) setNavWidth(clampNavWidth(stored));
    } catch { /* storage may be unavailable */ }
    return () => stopResize.current?.();
  }, []);
  useEffect(() => { setNavOverlayOpen(false); }, [pathname]);
  useEffect(() => {
    if (!navOverlayOpen) return;
    const close = (event: KeyboardEvent) => { if (event.key === "Escape") setNavOverlayOpen(false); };
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [navOverlayOpen]);
  const persistNavWidth = (value: number) => {
    try { localStorage.setItem("rumahl.settings.sidenav-width", String(value)); } catch { /* ignore */ }
  };
  const applyNavWidth = (value: number) => {
    const next = clampNavWidth(value);
    setNavWidth(next);
    return next;
  };
  const beginResize = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const startX = event.clientX;
    const startWidth = navWidth ?? event.currentTarget.parentElement?.querySelector<HTMLElement>(".settings-sidebar")?.getBoundingClientRect().width ?? 184;
    let next = startWidth;
    setResizing(true);
    const previousCursor = document.body.style.cursor;
    const previousSelect = document.body.style.userSelect;
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    const move = (moveEvent: PointerEvent) => { next = applyNavWidth(startWidth + moveEvent.clientX - startX); };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
      window.removeEventListener("pointercancel", stop);
      document.body.style.cursor = previousCursor;
      document.body.style.userSelect = previousSelect;
      setResizing(false);
      persistNavWidth(next);
      stopResize.current = null;
    };
    stopResize.current = stop;
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
    window.addEventListener("pointercancel", stop);
  };
  const resizeWithKeyboard = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const current = navWidth ?? event.currentTarget.parentElement?.querySelector<HTMLElement>(".settings-sidebar")?.getBoundingClientRect().width ?? 184;
    const next = applyNavWidth(event.key === "Home" ? 150 : event.key === "End" ? 420 : current + (event.key === "ArrowRight" ? 12 : -12));
    persistNavWidth(next);
  };
  const content = useRoutes([
    { index: true, element: <SettingsOverview /> },
    { path: "device", element: <Navigate to="/settings/system/client" replace /> },
    { path: "account", Component: AccountSettings },
    { path: "account/sessions", Component: AccountSessionsSettings },
    { path: "display", Component: DisplayOverview },
    { path: "display/dock", Component: DockSettings },
    { path: "display/appearance", element: <DisplaySettings section="appearance" /> },
    { path: "display/wallpaper", Component: WallpaperSettings },
    { path: "display/typography", element: <DisplaySettings section="typography" /> },
    { path: "display/surface", element: <DisplaySettings section="surface" /> },
    { path: "display/advanced", element: <Navigate to="/settings/display/appearance" replace /> },
    { path: "display/windows", Component: FullscreenChromeSettings },
    { path: "display/themes", Component: ThemeManager },
    { path: "display/themes/settings", Component: ThemeSettings },
    { path: "workspace", element: <Navigate to="/settings" replace /> },
    { path: "store", Component: StoreSettings },
    { path: "apps", Component: AppsSettings },
    { path: "apps/system/:systemId", Component: SystemAppSettings },
    { path: "apps/:appId", element: <AppManagement page="info" /> },
    { path: "apps/:appId/settings", element: <AppManagement page="settings" /> },
    { path: "apps/:appId/logs", element: <AppManagement page="logs" /> },
    { path: "apps/:appId/subapps/:subappId", Component: AppManagement },
    { path: "accessibility", Component: AccessibilitySettings },
    { path: "mobile", Component: MobileSettings },
    { path: "updates", Component: UpdatesSettings },
    { path: "os", Component: OsModeSettings },
    { path: "system", Component: SystemSettings },
    { path: "system/hardware", Component: HardwareSettings },
    { path: "system/network", Component: NetworkSettings },
    { path: "system/storage", Component: StorageSettings },
    { path: "system/client", Component: ClientSettingsPage },
    { path: "system/device", element: <Navigate to="/settings/system/client" replace /> },
    { path: "system/version", element: <Navigate to="/settings/system" replace /> },
    { path: "system/about", Component: AboutSettings },
    { path: "system/releases", Component: ReleaseSettings },
    { path: "system/licenses", Component: LicenseSettings },
    ...(admin ? [
      { path: "admin/users", Component: AdminUsersSettings },
      { path: "admin/users/sessions", Component: AdminSessionsSettings },
      { path: "admin/users/roles", element: <Navigate to="/settings/admin/users" replace /> },
      { path: "admin/users/:id", Component: AdminUserDetailSettings },
      { path: "admin/roles", element: <Navigate to="/settings/admin/users" replace /> },
      { path: "admin/sessions", element: <Navigate to="/settings/admin/users/sessions" replace /> },
      { path: "admin/policies", Component: AdminPoliciesSettings },
      { path: "admin/groups", Component: AdminGroupsSettings },
      { path: "admin/audit", Component: AdminAuditSettings }
    ] : []),
    { path: "*", Component: UnavailablePage }
  ]);
  const themeName = themes.find(item => item.id === theme.id)?.name ?? theme.name;
  const dockSettingsActive = pathname === "/settings/display/dock" || pathname.startsWith("/settings/display/dock/");
  const systemArea = (area: string) => pathname === `/settings/system/${area}` || pathname.startsWith(`/settings/system/${area}/`);
  const navGroups: { key: string; title?: string; items: { to: string; label: string; icon: ReactNode; active: boolean; alert?: "warning" | "error" }[] }[] = [
    { key: "start", items: [
      { to: "/settings", label: t("settings.start"), icon: <HomeIcon />, active: pathname === "/settings" }
    ] },
    { key: "personal", title: t("settings.group.personal"), items: [
      { to: "/settings/account", label: t("settings.account"), icon: <UserIcon />, active: pathname.startsWith("/settings/account") },
      { to: "/settings/display", label: t("settings.personalization"), icon: <DesktopIcon />, active: pathname.startsWith("/settings/display") && !dockSettingsActive },
      { to: "/settings/display/dock", label: t("settings.dock"), icon: <DockGlyph />, active: dockSettingsActive },
      { to: "/settings/accessibility", label: t("settings.accessibility"), icon: <PulseIcon />, active: pathname.startsWith("/settings/accessibility") },
      ...(mode === "mobile" ? [{ to: "/settings/mobile", label: t("settings.mobile"), icon: <PhoneIcon />, active: pathname.startsWith("/settings/mobile") }] : [])
    ] },
    { key: "apps", title: t("settings.group.apps"), items: [
      { to: "/settings/store", label: t("storeSources.title"), icon: <StoreIcon />, active: pathname.startsWith("/settings/store") },
      { to: "/settings/apps", label: t("settings.apps"), icon: <GridIcon />, active: pathname.startsWith("/settings/apps") }
    ] },
    { key: "system", title: t("settings.group.system"), items: [
      { to: "/settings/updates", label: t("settings.updates"), icon: <RefreshIcon />, active: pathname.startsWith("/settings/updates") },
      { to: "/settings/os", label: t("settings.osMode"), icon: <ShieldIcon />, active: pathname.startsWith("/settings/os") },
      { to: "/settings/system/hardware", label: t("settings.system.hardware"), icon: <GridIcon />, active: systemArea("hardware") },
      { to: "/settings/system/network", label: t("settings.system.network"), icon: <PulseIcon />, active: systemArea("network") },
      { to: "/settings/system/storage", label: t("settings.system.storage"), icon: <GridIcon />, active: systemArea("storage"), ...(storageAlert ? { alert: storageAlert } : {}) },
      { to: "/settings/system", label: t("settings.system"), icon: <ShieldIcon />, active: pathname.startsWith("/settings/system") && !["hardware", "network", "storage", "client", "releases"].some(systemArea) },
      { to: "/settings/system/client", label: t("settings.system.client"), icon: <DesktopIcon />, active: systemArea("client") },
      { to: "/settings/system/releases", label: t("updates.releaseSettings"), icon: <RefreshIcon />, active: systemArea("releases") }
    ] },
    ...(admin ? [{ key: "admin", title: t("settings.group.admin"), items: [
      { to: "/settings/admin/users", label: t("settings.admin.users"), icon: <UserIcon />, active: pathname.startsWith("/settings/admin/users") },
      { to: "/settings/admin/policies", label: t("settings.admin.policies"), icon: <ShieldIcon />, active: pathname.startsWith("/settings/admin/policies") },
      { to: "/settings/admin/groups", label: t("settings.admin.groups"), icon: <UserIcon />, active: pathname.startsWith("/settings/admin/groups") },
      { to: "/settings/admin/audit", label: t("settings.admin.audit"), icon: <DocumentIcon />, active: pathname.startsWith("/settings/admin/audit") }
    ] }] : [])
  ];
  const layoutStyle = navWidth === null ? undefined : ({ "--settings-nav-width": `${navWidth}px` } as CSSProperties);
  const toggleNav = () => setNavOverlayOpen(value => !value);
  return <SettingsNavContext value={{ open: navOverlayOpen, toggle: toggleNav }}>
    <div className="window-body settings-layout" data-resizing={resizing ? "true" : undefined} data-nav-overlay={navOverlayOpen ? "true" : undefined} style={layoutStyle}>
      <button type="button" className="settings-skip-content" onClick={() => {
        setNavOverlayOpen(false);
        contentsRef.current?.focus();
      }}>{t("settings.accessibility.skipSettingsNav")}</button>
      {navOverlayOpen ? <button type="button" className="settings-nav-backdrop" tabIndex={-1}
        aria-label={t("settings.closeNavigation")} onClick={() => setNavOverlayOpen(false)} /> : null}
      <aside id="settings-sidebar" className="sidebar settings-sidebar">
        <RumahlTooltip content={t(navOverlayOpen ? "settings.closeNavigation" : "settings.openNavigation")}>
          <button type="button" className="settings-nav-overlay-toggle"
            aria-label={t(navOverlayOpen ? "settings.closeNavigation" : "settings.openNavigation")}
            aria-expanded={navOverlayOpen} aria-controls="settings-sidebar" onClick={toggleNav}>
            {navOverlayOpen ? <WindowCloseIcon /> : <SettingsMenuIcon />}
          </button>
        </RumahlTooltip>
        <div className="side-profile settings-identity">
          <AccountMenu className="settings-avatar" align="left" />
          <div><strong>{snapshot.user.displayName}</strong><div className="small">{t(`mode.${preferences.mode}`)} · {themeName}</div></div>
        </div>
        <nav aria-label={t("nav.settings")}>
          {navGroups.map(group => <Fragment key={group.key}>
            {group.title ? <div className="nav-heading">{group.title}</div> : null}
            {group.items.map(item => <RumahlTooltip key={item.to} content={item.label}>
              <ShellLink className="nav-item" to={item.to}
                aria-label={item.label} aria-current={item.active ? "page" : undefined}
                onClick={() => setNavOverlayOpen(false)}>
                {item.icon}<span>{item.label}</span>
                {item.alert ? <span className="settings-nav__alert" data-level={item.alert} role="img" aria-label={t("storage.low.indicator")} title={t("storage.low.indicator")}>!</span> : null}
              </ShellLink>
            </RumahlTooltip>)}
          </Fragment>)}
        </nav>
        <div className="side-bottom"><div className="build">{live?.demo ? osName(true) : <>rumahl OS <b>Preview</b></>}<br />{themeName}</div></div>
      </aside>
      <div className="settings-resizer" role="separator" aria-orientation="vertical" aria-label={t("settings.resizeSidebar")}
        aria-valuemin={150} aria-valuemax={420} aria-valuenow={Math.round(navWidth ?? 232)} tabIndex={0}
        onPointerDown={beginResize} onKeyDown={resizeWithKeyboard}
        onDoubleClick={() => { setNavWidth(null); try { localStorage.removeItem("rumahl.settings.sidenav-width"); } catch { /* ignore */ } }} />
      <div ref={contentsRef} className="content settings-content" key={pathname} tabIndex={-1}
        role="region" aria-label={t("settings.accessibility.settingsContent")}>
        <div className="settings-column">{content}</div>
      </div>
    </div>
  </SettingsNavContext>;
}

function useSystemRows() {
  const { t } = useI18n();
  return [
    { to: "/settings/system/about", icon: <InfoIcon />, title: t("settings.system.about"), subtitle: t("settings.system.aboutHelp") },
    { to: "/app/tasks", icon: <span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={{ id: "tasks", title: t("tasks.title"), system: true }} /></span>, title: t("tasks.title"), subtitle: t("settings.tasksHelp") },
    { to: "/activity", icon: <span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={{ id: "activity", title: t("nav.activity"), system: true }} /></span>, title: t("nav.activity"), subtitle: t("settings.system.activityHelp") },
    { to: "/settings/system/licenses", icon: <DocumentIcon />, title: t("settings.system.licenses"), subtitle: t("settings.system.licensesHelp") }
  ];
}

function SettingsOverview() {
  const { t } = useI18n();
  const settings = useShellPreferences();
  const { mode, snapshot, live } = useShell();
  const { data: systemData } = useSystemInfo(live?.request);
  const storageAlert = systemData?.system.storage.level === "error" ? "error" as const
    : systemData?.system.storage.level === "warning" ? "warning" as const
      : undefined;
  const { theme } = useTheme();
  const [query, setQuery] = useState("");
  const systemRows = useSystemRows();
  const needle = query.trim().toLocaleLowerCase();
  const groups = [
    { key: "personal", title: t("settings.group.personal"), rows: [
      { to: "/settings/account", icon: <UserIcon />, title: t("settings.account"), subtitle: t("settings.accountHelp") },
      { to: "/settings/display", icon: <DesktopIcon />, title: t("settings.personalization"), subtitle: `${t(`mode.${settings.mode}`)} · ${themes.find(item => item.id === theme.id)?.name ?? theme.name}` },
      { to: "/settings/display/dock", icon: <DockGlyph />, title: t("settings.dock"), subtitle: t("settings.dockHelp") },
      { to: "/settings/accessibility", icon: <PulseIcon />, title: t("settings.accessibility"), subtitle: t("settings.accessibilityHelp") },
      ...(mode === "mobile" ? [{ to: "/settings/mobile", icon: <PhoneIcon />, title: t("settings.mobile"), subtitle: t("mobile.help") }] : []),
      ...(needle ? displayOverviewRows.filter(row => row.to !== "/settings/display/dock").map(row => ({
        to: row.to, title: t(row.title), subtitle: t(row.help), icon: <DesktopIcon />
      })) : [])
    ] },
    { key: "apps", title: t("settings.group.apps"), rows: [
      { to: "/settings/store", icon: <span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={{ id: "store", title: t("store.title"), system: true }} /></span>, title: t("storeSources.title"), subtitle: t("storeSources.overviewHelp") },
      { to: "/settings/apps", icon: <GridIcon />, title: t("settings.apps"), subtitle: t("settings.appsHelp") }
    ] },
    { key: "system", title: t("settings.group.system"), rows: [
      { to: "/settings/updates", icon: <RefreshIcon />, title: t("settings.updates"), subtitle: t("settings.updatesHelp") },
      { to: "/settings/os", icon: <ShieldIcon />, title: t("settings.osMode"), subtitle: t("settings.osModeHelp") },
      { to: "/settings/system/hardware", icon: <GridIcon />, title: t("settings.system.hardware"), subtitle: t("settings.system.hardwareHelp") },
      { to: "/settings/system/network", icon: <PulseIcon />, title: t("settings.system.network"), subtitle: t("settings.system.networkHelp") },
      { to: "/settings/system/storage", icon: <GridIcon />, title: t("settings.system.storage"), subtitle: t("settings.system.storageHelp"), ...(storageAlert ? { alert: storageAlert } : {}) },
      { to: "/settings/system", icon: <ShieldIcon />, title: t("settings.system"), subtitle: t("settings.systemHelp") },
      { to: "/settings/system/client", icon: <DesktopIcon />, title: t("settings.system.client"), subtitle: t("settings.system.clientHelp") },
      ...(needle ? systemRows : [])
    ] },
    { key: "admin", title: t("settings.group.admin"), rows: isAdministrator(snapshot.user.role) ? [
      { to: "/settings/admin/users", icon: <UserIcon />, title: t("settings.admin.users"), subtitle: t("settings.admin.usersHelp") },
      { to: "/settings/admin/policies", icon: <ShieldIcon />, title: t("settings.admin.policies"), subtitle: t("settings.admin.policiesHelp") },
      { to: "/settings/admin/groups", icon: <UserIcon />, title: t("settings.admin.groups"), subtitle: t("settings.admin.groupsHelp") },
      { to: "/settings/admin/audit", icon: <DocumentIcon />, title: t("settings.admin.audit"), subtitle: t("settings.admin.auditHelp") }
    ] : [] }
  ].map(group => ({
    ...group,
    rows: group.rows.filter(row => [group.title, row.title, row.subtitle].some(value => value.toLocaleLowerCase().includes(needle)))
  })).filter(group => group.rows.length);

  return <section className="display-settings settings-overview">
    <SettingsHeading title={t("settings.start")} help={t("settings.overviewHelp")} />
    <div className="settings-find">
      <RumahlSearchField aria-label={t("settings.search")} placeholder={t("settings.search")}
        clearLabel={t("settings.clearSearch")} value={query} onValueChange={setQuery} />
    </div>
    {groups.length === 0 ? <EmptyState announce title={t("settings.noResults")} icon={<SearchIcon />} /> : null}
    {groups.length > 0 ? <div className="settings-overview__groups">
      {groups.map(group => <section key={group.key} data-category={group.key}>
        <h3 className="section-title">{group.title}</h3>
        <div className="settings-group settings-nav">
          {group.rows.map(row => <NavRow key={row.to} {...row} />)}
        </div>
      </section>)}
    </div> : null}
  </section>;
}

function AccountSettings() {
  const account = useAccount();
  const canSignOut = featureReady(useFeatures()["session.signOut"]);
  const { t } = useI18n();
  const { snapshot } = useShell();
  return <section className="display-settings">
    <SettingsHeading title={t("settings.account")} help={t("settings.accountHelp")} back="/settings" />
    <h3 className="section-title">{t("settings.account.profile")}</h3>
    <GroupContainer>
      <GroupRow title={t("settings.account.displayName")} description={snapshot.user.displayName}>
        <div className="settings-profile-actions">
          {account?.failed
            ? <Button onClick={account.retry}>{t("route.retry")}</Button>
            : <Button onClick={account?.edit} disabled={!account?.canEdit}>{t("profile.edit")}</Button>}
          <AccountMenu className="settings-account-avatar" />
        </div>
      </GroupRow>
      <GroupRow title={t("settings.account.locale")} value={snapshot.user.locale} />
      <GroupRow title={t("settings.account.role")} value={t(`admin.role.${snapshot.user.role ?? "user"}`)} />
    </GroupContainer>
    {account?.failed && <p role="alert">{t("profile.loadFailed")}</p>}
    <h3 className="section-title">{t("settings.account.session")}</h3>
    <GroupContainer>
      <GroupRow title={t("settings.account.sessions")} description={t("settings.account.sessionsRowHelp")}>
        <ShellLink className="btn btn--secondary btn--sm" to="/settings/account/sessions">{t("settings.account.manageSessions")}</ShellLink>
      </GroupRow>
      <GroupRow title={t("settings.account.signOut")} description={t("settings.account.signOutHelp")}>
        <Button variant="danger" type="submit" form="rumahl-sign-out" disabled={!canSignOut}>{t("settings.account.signOut")}</Button>
      </GroupRow>
    </GroupContainer>
  </section>;
}

function AppsSettings() {
  const statusId = useId();
  const { t } = useI18n();
  const statusIndicators = useAppStatusIndicators();
  const disabled = useDisabledApps();
  const managed = useShellApps({ includeDisabled: true, includeSystemComponents: true, includeBackground: true });
  const apps = managed.filter((app) => app.managePath && !app.subapp);
  const subapps = managed.filter((app) => app.subapp);
  const systemApps = managed.filter((app) => app.system && app.kind === "app");
  return <section className="display-settings">
    <SettingsHeading title={t("settings.apps")} help={t("settings.appsHelp")} back="/settings" />
    <GroupContainer>
      <GroupRow title={t("settings.appStatusIndicators")} description={t("settings.appStatusIndicatorsHelp")} controlId={statusId}>
        <RumahlSwitch id={statusId} checked={statusIndicators} onChange={(event) => setAppStatusIndicators(event.target.checked)} />
      </GroupRow>
    </GroupContainer>
    {apps.length
      ? <div className="settings-group settings-nav">
          {apps.map((app) => <NavRow key={app.id} to={app.managePath!} title={app.title}
            subtitle={disabled.includes(app.id) ? t("settings.appDisabled") : app.background ? t("settings.appBackground") : t("settings.appManage")}
            icon={<span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={app} /></span>} />)}
        </div>
      : <p className="settings-footnote">{t("settings.appsEmpty")}</p>}
    {subapps.length ? <>
      <h3 className="section-title">{t("stream.subapps")}</h3>
      <div className="settings-group settings-nav">
        {subapps.map(app => <NavRow key={app.id} to={app.managePath!} title={app.title}
          subtitle={managed.find(parent => parent.id === app.subapp?.parent)?.title ?? ""}
          icon={<span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={app} /></span>} />)}
      </div>
    </> : null}
    {systemApps.length ? <>
      <h3 className="section-title">{t("settings.systemApps")}</h3>
      <div className="settings-group">
        {systemApps.map(app => <NavRow key={app.id} to={app.settingsPath!} title={app.title}
          subtitle={disabled.includes(app.id) ? t("settings.appDisabled") : t("settings.appManage")}
          icon={<span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={app} /></span>} />)}
      </div>
    </> : null}
  </section>;
}

function SystemAppSettings() {
  const { systemId } = useParams();
  const { t } = useI18n();
  const { dispatch } = useShell();
  const id = useId();
  const disabled = useDisabledApps();
  const app = useShellApps({ includeDisabled: true }).find(item => item.system && item.kind === "app" && item.id === systemId);
  if (!app) return <UnavailablePage />;
  const extraSettings = findFirstPartyApp(app.id)?.settingsPath;
  const appDetails = firstPartyAppDetails(app.id);
  return <section className="display-settings">
    <SettingsHeading title={app.title} help={t("settings.appManage")} back="/settings/apps" />
    <AppSettingsOverview app={app} status={disabled.includes(app.id) ? t("settings.appDisabled") : undefined} />
    {appDetails?.infoBox ? <AppInfoBox info={appDetails.infoBox} /> : null}
    <GroupContainer>
      <GroupRow title={t("settings.appEnabled")} description={t("settings.appEnabledHelp")} controlId={id}>
        <RumahlSwitch id={id} checked={!disabled.includes(app.id)} onChange={event => {
          const enabled = event.target.checked;
          setAppEnabled(app.id, enabled);
          if (!enabled) dispatch({ type: "close-window", id: `app:${app.id}` });
        }} />
      </GroupRow>
    </GroupContainer>
    {app.id === "terminal" ? <TerminalSettings /> : null}
    {extraSettings ? <div className="settings-group settings-nav">
      <NavRow to={extraSettings} title={t("appSettings.open")} />
    </div> : null}
  </section>;
}

function AppSettingsOverview({ app, version, typeLabel, status, background }: {
  app: ShellApp;
  version?: string | undefined;
  typeLabel?: string | undefined;
  status?: ReactNode;
  background?: boolean;
}) {
  const { t } = useI18n();
  const { open } = useShell();
  const appDetails = firstPartyAppDetails(app.id);
  return <div className="settings-group app-management__overview">
    <div className="setting app-management__identity">
      <span className="app-management__icon" data-app-icon aria-hidden="true"><AppIcon app={app} /></span>
      <div className="copy">
        <strong>{app.title}</strong>
        <p>{app.id}</p>
        {typeLabel || version || status || appDetails?.ai || background ? <ul className="app-management__facts">
          {appDetails?.ai ? <li className="app-management__ai-fact"><AiBadge /><span>{t("store.aiCreated")}</span></li> : null}
          {background ? <li>{t("settings.appBackground")}</li> : null}
          {typeLabel ? <li>{typeLabel}</li> : null}
          {version ? <li>{t("settings.appVersion")} {version}</li> : null}
          {status ? <li>{status}</li> : null}
        </ul> : null}
      </div>
      <div className="visual">
        {background
          ? null
          : <Button size="sm" variant="primary" disabled={!app.launchable} onClick={() => open(app.path)}>{t("settings.appOpen")}</Button>}
      </div>
    </div>
  </div>;
}

type AppManagementPage = "info" | "settings" | "logs";

function AppManagement({ page = "info" }: { page?: AppManagementPage }) {
  const { appId = "", subappId } = useParams();
  const { apps, status } = useAppCatalog();
  const shellApps = useShellApps({ includeDisabled: true, includeSystemComponents: true, includeBackground: true });
  const { t } = useI18n();
  const app = shellApps.find((entry) => entry.id === appId && (entry.managePath || subappId));
  if (status === "loading" && !app) return <LoadingStatus label={t("apps.loading")} />;
  if (!app) return <section className="display-settings">
    <SettingsHeading title={t("settings.apps")} help={t("settings.appsHelp")} back="/settings/apps" />
    <p role="alert">{t("settings.appMissing")}</p>
  </section>;
  if (subappId) return <SubappManagement parent={app} subappId={subappId} />;
  return <AppManagementBody app={app} details={apps.find((entry) => entry.id === app.id)} page={page} />;
}

function SubappManagement({ parent, subappId }: { parent: ShellApp; subappId: string }) {
  const { t } = useI18n();
  const { owner, inventory } = useRuntimeSubapps();
  const apps = useShellApps({ includeDisabled: true });
  const app = apps.find(entry => entry.subapp?.parent === parent.id && entry.subapp.id === subappId);
  const child = inventory[parent.id]?.find(entry => entry.id === subappId);
  return <section className="display-settings">
    <SettingsHeading title={app?.title ?? t("stream.subapps")} help={parent.title} back={parent.managePath ?? "/settings/apps"} />
    {app && child ? <>
      <AppSettingsOverview app={app} />
      <GroupContainer>
        <GroupRow title={t("settings.subappDesktop")} controlId="subapp-desktop-shortcut">
          <RumahlSwitch id="subapp-desktop-shortcut" checked={child.pinned} disabled={!owner}
            onChange={event => { if (owner) pinRuntimeSubapp(owner, parent.id, child.id, event.target.checked); }} />
        </GroupRow>
      </GroupContainer>
    </> : <p role="status">{t("settings.appMissing")}</p>}
  </section>;
}

function AppManagementBody({ app, details, page }: { app: ShellApp; details?: InstalledApp | undefined; page: AppManagementPage }) {
  const { t, locale } = useI18n();
  const { live, open, state, dispatch } = useShell();
  const policy = useOsModePolicy();
  const disabled = useDisabledApps();
  const managedApps = useShellApps({ includeDisabled: true, includeSystemComponents: true, includeBackground: true });
  const sectionId = useId();
  const subapps = managedApps.filter((entry) => entry.subapp?.parent === app.id);
  const catalog = useAppCatalog();
  const [grantState, setGrantState] = useState<AppGrantState | null>(null);
  const [grantFailed, setGrantFailed] = useState(false);
  const [grantBusy, setGrantBusy] = useState<string | null>(null);
  const [runtime, setRuntime] = useState<AppRuntime["state"] | null>(null);
  const [runtimeUsage, setRuntimeUsage] = useState<AppRuntimeUsage>();
  const [runtimeBusy, setRuntimeBusy] = useState(false);
  const [runtimeError, setRuntimeError] = useState<string | null>(null);
  const [lifecycleMode, setLifecycleMode] = useState<AppLifecycle>(
    details?.lifecycle === "always-on" ? "always-on" : "on-demand",
  );
  const [lifecycleBusy, setLifecycleBusy] = useState(false);
  const [lifecycleError, setLifecycleError] = useState<string | null>(null);
  const [sensors, setSensors] = useState<SystemSensors | null>(null);
  const [resourceHistory, setResourceHistory] = useState<readonly SystemSensors["metrics"][]>([]);
  const [sensorsError, setSensorsError] = useState(false);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const [uninstalling, setUninstalling] = useState(false);
  const [uninstallError, setUninstallError] = useState<string | null>(null);
  const firstPartyDetails = firstPartyAppDetails(app.id);
  const isContainer = details?.runtime === "container";
  const background = app.background === true;
  const lifecycle = lifecycleMode;
  const runtimeKind = details?.runtime;
  const category = details ? appCategory(details) : null;
  const typeLabel = category === "server"
    ? t(background ? "settings.appType.background" : "settings.appType.server")
    : category === "linuxRuntime"
      ? t("settings.appType.linuxRuntime")
      : category === "systemApp"
        ? t("settings.appType.systemApp")
        : category === "systemService"
          ? t("settings.appType.systemService")
          : category === "native"
            ? t("settings.appType.native")
            : t("settings.appType.unknown");
  const nativeRunning = state.windows.some((item) => item.id === `app:${app.id}` || item.id.startsWith(`app:${app.id}#`) || item.location === app.path || item.location?.startsWith(`${app.path}/`));
  const linuxRuntime = catalog.apps
    .filter((entry) => entry.id === "com.rumahl.linux-runtime")
    .sort((left, right) => compareVersions(right.version, left.version))[0];

  useEffect(() => {
    if (!live || !details) { setGrantState(null); setGrantFailed(false); return; }
    const controller = new AbortController();
    fetchAppGrantState(live.request, details, controller.signal)
      .then((value) => { if (!controller.signal.aborted) { setGrantState(value); setGrantFailed(false); } })
      .catch(() => { if (!controller.signal.aborted) setGrantFailed(true); });
    return () => controller.abort();
  }, [live, details]);

  useEffect(() => {
    setLifecycleMode(details?.lifecycle === "always-on" ? "always-on" : "on-demand");
    setLifecycleError(null);
  }, [app.id, details?.installationId, details?.version, details?.lifecycle]);

  const changeLifecycle = async (alwaysOn: boolean): Promise<void> => {
    if (!live || !details || lifecycleBusy) return;
    setLifecycleBusy(true);
    setLifecycleError(null);
    try {
      const result = await updateAppLifecycle(
        live.request,
        details,
        alwaysOn ? "always-on" : "on-demand",
        new AbortController().signal,
      );
      setLifecycleMode(result.lifecycle);
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
    } catch (failure) {
      setLifecycleError(formatAppActionError(t, failure));
    } finally {
      setLifecycleBusy(false);
    }
  };

  const refreshGrants = async (): Promise<void> => {
    if (!live || !details) return;
    try {
      setGrantState(await fetchAppGrantState(live.request, details, new AbortController().signal));
      setGrantFailed(false);
    } catch {
      setGrantFailed(true);
    }
  };

  const allowPermission = async (permission: string): Promise<void> => {
    if (!live || !details || grantBusy) return;
    setGrantBusy(permission);
    try {
      await issueAppGrant(live.request, details, { permission, resources: [], validity: "durable" }, new AbortController().signal);
      await refreshGrants();
    } catch {
      setGrantFailed(true);
    } finally {
      setGrantBusy(null);
    }
  };

  const revokePermission = async (permission: string): Promise<void> => {
    if (!live || !details || grantBusy || !grantState) return;
    const now = Math.floor(Date.now() / 1000);
    const active = grantState.grants.filter((grant) =>
      grant.permission === permission && (grant.expiresAt === null || grant.expiresAt > now));
    if (active.length === 0) return;
    setGrantBusy(permission);
    try {
      for (const grant of active) {
        await revokeAppGrant(live.request, details, grant.id, new AbortController().signal);
      }
      await refreshGrants();
    } catch {
      setGrantFailed(true);
    } finally {
      setGrantBusy(null);
    }
  };

  useEffect(() => {
    setRuntime(null);
    setRuntimeUsage(undefined);
    const request = live?.request;
    if (!request || !details || !isContainer) return;
    const controller = new AbortController();
    let timer: number | undefined;
    const load = async () => {
      try {
        const value = await fetchAppRuntime(request, details, controller.signal, true);
        if (!controller.signal.aborted) {
          setRuntime(value.state);
          setRuntimeUsage(value.usage);
        }
      } catch {
        if (!controller.signal.aborted) {
          setRuntime(null);
          setRuntimeUsage(undefined);
        }
      } finally {
        if (!controller.signal.aborted) timer = window.setTimeout(() => { void load(); }, 5000);
      }
    };
    void load();
    return () => { controller.abort(); window.clearTimeout(timer); };
  }, [live, details, isContainer]);

  useEffect(() => {
    setResourceHistory([]);
    if (!live || !details || !isContainer || page !== "info") { setSensors(null); setSensorsError(false); return; }
    let stopped = false;
    let pending = false;
    const load = async () => {
      if (pending) return;
      pending = true;
      try {
        const value = (await fetchSystemInfo(live.request)).hardware.sensors;
        if (stopped) return;
        setSensors(value);
        setSensorsError(false);
        setResourceHistory((previous) => [...previous, value.metrics].slice(-30));
      } catch {
        if (!stopped) { setSensors(null); setSensorsError(true); }
      } finally {
        pending = false;
      }
    };
    void load();
    const timer = window.setInterval(() => { void load(); }, 5000);
    return () => { stopped = true; window.clearInterval(timer); };
  }, [live, details, isContainer, page]);

  async function runRuntime(action: "start" | "stop" | "restart") {
    if (!live || !details || !isContainer || runtimeBusy) return;
    setRuntimeBusy(true);
    setRuntimeError(null);
    const controller = new AbortController();
    try {
      if (action === "restart") {
        await controlAppRuntime(live.request, details, "stop", controller.signal, () => setRuntime("stopped"));
        const value = await controlAppRuntime(live.request, details, "start", controller.signal, () => setRuntime("running"));
        setRuntime(value.state);
      } else {
        const value = await controlAppRuntime(live.request, details, action, controller.signal, (operation) => {
          if (operation.state === "running") setRuntime(action === "start" ? "running" : "stopped");
        });
        setRuntime(value.state);
      }
    } catch (failure) {
      setRuntimeError(formatAppActionError(t, failure));
    } finally {
      setRuntimeBusy(false);
    }
  }

  async function uninstall() {
    if (!live || !details || uninstalling) return;
    setUninstalling(true);
    setUninstallError(null);
    const controller = new AbortController();
    try {
      await uninstallApp(live.request, details, controller.signal, false, (operation) => {
        if (operation.state === "running") setUninstallError(null);
      });
      window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
      open("/settings/apps");
    } catch (failure) {
      setUninstallError(formatAppActionError(t, failure));
    } finally {
      setUninstalling(false);
    }
  }

  const tabs: { id: AppManagementPage; to: string; label: string }[] = [
    { id: "info", to: `/settings/apps/${encodeURIComponent(app.id)}`, label: t("settings.appTabInfo") },
    { id: "settings", to: `/settings/apps/${encodeURIComponent(app.id)}/settings`, label: t("settings.appTabSettings") },
    { id: "logs", to: `/settings/apps/${encodeURIComponent(app.id)}/logs`, label: t("settings.appTabLogs") },
  ];

  return <>
    <section className="display-settings app-management" data-app-page={page}>
      <SettingsHeading title={app.title} help={t("settings.appManageHelp")} back="/settings/apps" />
      <nav className="app-management__tabs" aria-label={t("settings.appSections")}>
        {tabs.map((tab) => <ShellLink key={tab.id} to={tab.to} className="app-management__tab"
          aria-current={page === tab.id ? "page" : undefined}>
          {tab.label}
          {tab.id === "info" && isContainer ? <span className={`app-management__tab-dot app-management__status--${runtime === "running" ? "running" : runtime === "stopped" ? "stopped" : "unknown"}`} aria-hidden="true" /> : null}
        </ShellLink>)}
      </nav>

      {page === "info" ? <>
        <AppSettingsOverview
          app={app}
          version={details?.version}
          typeLabel={details ? typeLabel : undefined}
          background={background}
          status={isContainer
            ? <span className={`app-management__status app-management__status--${runtime === "running" ? "running" : runtime === "stopped" ? "stopped" : "unknown"}`}>
                <i aria-hidden="true" />{t(runtime === "running" ? "settings.appRuntime.running" : runtime === "stopped" ? "settings.appRuntime.stopped" : "settings.appRuntime.unavailable")}
              </span>
            : disabled.includes(app.id)
              ? t("settings.appDisabled")
              : runtimeKind
                ? <span className={`app-management__status app-management__status--${nativeRunning ? "running" : "unknown"}`}>
                    <i aria-hidden="true" />{t(nativeRunning ? "settings.appRuntime.running" : "settings.appRuntime.closed")}
                  </span>
                : undefined}
        />
        {firstPartyDetails?.infoBox ? <AppInfoBox info={firstPartyDetails.infoBox} /> : null}

        {details ? <>
          <h3 id={`${sectionId}-general`} tabIndex={-1} className="section-title app-management__section-title">{t("settings.appGeneral")}</h3>
          <div className="settings-group">
            {category === "linuxRuntime" ? <div className="setting setting--value">
              <div className="copy"><strong>{t("settings.appLinuxRuntime")}</strong><p>{t("settings.appLinuxRuntimeHelp")}</p></div>
              <div className="visual">
                {linuxRuntime
                  ? <span className="app-management__runtime">
                      <span className="app-management__value">{shellAppTitle(linuxRuntime.id, linuxRuntime.title)}</span>
                      <span className="app-management__runtime-version">{linuxRuntime.version}</span>
                    </span>
                  : <span className="app-management__value">{t("settings.appLinuxRuntimeMissing")}</span>}
              </div>
            </div> : null}
            <div className="setting">
              <div className="copy"><strong>{t("settings.appEnabled")}</strong><p>{t("settings.appEnabledHelp")}</p></div>
              <div className="visual"><RumahlSwitch aria-label={t("settings.appEnabled")} checked={!disabled.includes(app.id)} onChange={(event) => {
                const enabled = event.target.checked;
                setAppEnabled(app.id, enabled);
                if (!enabled) {
                  dispatch({ type: "close-window", id: `app:${app.id}` });
                  if (isContainer && live) void controlAppRuntime(live.request, { id: details.id, installationId: details.installationId }, "stop", new AbortController().signal).catch(() => undefined);
                }
              }} /></div>
            </div>
            {isContainer && details ? <div className="setting">
              <div className="copy">
                <strong>{t("settings.appAlwaysOn")}</strong>
                <p>{t("settings.appAlwaysOnHelp")}</p>
              </div>
              <div className="visual">
                <RumahlSwitch
                  aria-label={t("settings.appAlwaysOn")}
                  checked={lifecycleMode === "always-on"}
                  disabled={lifecycleBusy || disabled.includes(app.id)}
                  onChange={(event) => void changeLifecycle(event.target.checked)}
                />
              </div>
            </div> : <div className="setting setting--value">
              <div className="copy"><strong>{t("settings.appStartBehavior")}</strong><p>{t(`settings.appStartBehavior.${lifecycle}Help`)}</p></div>
              <div className="visual"><span className="app-management__value">{t(`settings.appStartBehavior.${lifecycle}`)}</span></div>
            </div>}
            {lifecycleError ? <p className="settings-footnote" role="alert">{lifecycleError}</p> : null}
            {policy.advancedSettings ? <div className="setting setting--value">
              <div className="copy"><strong>{t("settings.appInstallation")}</strong></div>
              <div className="visual"><code>{details.installationId}</code></div>
            </div> : null}
          </div>

          {subapps.length ? <>
            <h3 id={`${sectionId}-subapps`} tabIndex={-1} className="section-title app-management__section-title">{t("stream.subapps")}</h3>
            <div className="settings-group settings-nav">
              {subapps.map(entry => <NavRow key={entry.id} to={entry.managePath!} title={entry.title}
                icon={<span className="settings-nav__app" data-app-icon aria-hidden="true"><AppIcon app={entry} /></span>} />)}
            </div>
          </> : null}

          {isContainer ? <>
            <h3 id={`${sectionId}-server`} tabIndex={-1} className="section-title app-management__section-title">{t("settings.appControl")}</h3>
            <div className="settings-group">
              <div className="setting">
                <div className="copy">
                  <strong>{t("settings.appRuntime")}</strong>
                  <p><span className={`app-management__status app-management__status--${runtime ?? "unknown"}`}><i aria-hidden="true" />{runtime ? t(`settings.appRuntime.${runtime}`) : t("settings.appRuntime.unavailable")}</span></p>
                </div>
                <div className="visual app-management__actions">
                  <Button size="sm" variant="primary" leftIcon={<PlayIcon />} disabled={runtimeBusy || runtime === "running"} onClick={() => void runRuntime("start")}>{t("settings.appStart")}</Button>
                  <Button size="sm" variant="danger" leftIcon={<StopIcon />} disabled={runtimeBusy || runtime !== "running"} onClick={() => void runRuntime("stop")}>{t("settings.appStop")}</Button>
                  <Button size="sm" variant="secondary" leftIcon={<RefreshIcon />} disabled={runtimeBusy || runtime !== "running"} onClick={() => void runRuntime("restart")}>{t("settings.appRestart")}</Button>
                </div>
              </div>
              {details.connectors?.length ? <div className="setting setting--value">
                <div className="copy"><strong>{t("settings.appServerConnections")}</strong><p>{t("settings.appServerConnectionsHelp")}</p></div>
                <div className="visual app-management__connectors">{details.connectors.map((connector) => <code key={connector}>{connector}</code>)}</div>
              </div> : null}
              {runtimeError ? <p className="settings-footnote" role="alert">{runtimeError}</p> : null}
            </div>

            <AppPorts app={details} />

            <h3 className="section-title">{t("settings.appResources")}</h3>
            <GroupContainer>
              <GroupRow title={t("tasks.metric.cpu")} value={runtime === "running" && runtimeUsage ? `${formatNumber(locale, runtimeUsage.cpuPercent)} %` : "—"} />
              <GroupRow title={t("tasks.metric.memory")} value={runtime === "running" && runtimeUsage ? `${formatNumber(locale, runtimeUsage.memoryBytes / 1024 ** 2)} MiB` : "—"} />
            </GroupContainer>
            <h4 className="section-title">{t("tasks.usage.host")}</h4>
            <div className="settings-group">
              {sensors ? <>
                <div className="setting setting--value"><div className="copy"><strong>{t("settings.appHostname")}</strong></div><div className="visual"><code>{sensors.host ?? "—"}</code></div></div>
                {sensors.metrics.map((metric) => <div className="setting setting--value" key={metric.id}>
                  <div className="copy"><strong>{metric.id === "cpu" ? t("settings.appMetric.cpu") : metric.id === "memory" ? t("settings.appMetric.memory") : metric.id === "temperature" ? t("settings.appMetric.temperature") : metric.label}</strong></div>
                  <div className="visual"><span className="app-management__value">{metric.value}{metric.unit}</span></div>
                </div>)}
                {sensors.uptime !== null ? <div className="setting setting--value"><div className="copy"><strong>{t("settings.appUptime")}</strong></div><div className="visual"><span className="app-management__value">{formatUptime(sensors.uptime)}</span></div></div> : null}
              </> : <div className="setting"><div className="copy">{sensorsError ? <strong>{t("settings.appResourcesUnavailable")}</strong> : <LoadingStatus className="loading-status--inline" label={t("settings.appResourcesLoading")} />}</div></div>}
            </div>
            {sensors?.metrics.length ? <>
              <p className="settings-footnote">{t("settings.appResourceChartHelp")}</p>
              <div className="activity-manager__metrics app-management__resource-charts">
                {sensors.metrics.map((metric) => <ResourceMetricCard key={metric.id}
                  {...metric} locale={locale} windowSize={30}
                  values={resourceHistory.map((sample) => sample.find((entry) => entry.id === metric.id)?.value ?? null)} />)}
              </div>
            </> : null}
          </> : null}
        </> : null}
      </> : null}

      {page === "settings" ? <>
        {details ? <>
          <AppManifestSettings key={`${details.installationId}:${details.version}`} app={details} />
          <AppEnvironmentEditor key={`env:${details.installationId}:${details.version}`} app={details} />

          <h3 id={`${sectionId}-permissions`} tabIndex={-1} className="section-title app-management__section-title">{t("settings.appPermissions")}</h3>
          <div className="settings-group">
            {grantFailed && !grantState
              ? <div className="setting"><div className="copy"><p role="alert">{t("appPermissions.unavailable")}</p></div></div>
              : !grantState
                ? <div className="setting"><div className="copy"><LoadingStatus className="loading-status--inline" label={t("apps.loading")} /></div></div>
                : grantState.requests.length === 0
                  ? <div className="setting">
                      <div className="copy"><strong>{t("settings.appNoPermissions")}</strong><p>{t("settings.appNoPermissionsHelp")}</p></div>
                    </div>
                  : grantState.requests.map((request) => {
                      const now = Math.floor(Date.now() / 1000);
                      const granted = grantState.grants.some((grant) =>
                        grant.permission === request.permission && (grant.expiresAt === null || grant.expiresAt > now));
                      const description = permissionDescription(t, request.permission);
                      return <div className="setting setting--value app-management__permission" key={request.permission}>
                        <div className="copy">
                          <strong>{permissionLabel(t, request.permission)}{request.required ? <span className="app-setting__required">{t("appPermissions.required")}</span> : null}</strong>
                          <p>{description}{request.reason ? ` · ${request.reason}` : ""} · <code>{request.permission}</code></p>
                        </div>
                        <div className="visual app-management__permission-actions">
                          <span className={granted ? "app-management__granted" : "app-management__value"}>
                            {granted ? t("settings.appGranted") : t("settings.appNotGranted")}
                          </span>
                          {granted
                            ? <Button size="sm" variant="ghost" loading={grantBusy === request.permission} disabled={Boolean(grantBusy)} onClick={() => void revokePermission(request.permission)}>{t("settings.appRevokePermission")}</Button>
                            : !isResourceScopedPermission(request.permission)
                              ? <Button size="sm" variant="secondary" loading={grantBusy === request.permission} disabled={Boolean(grantBusy)} onClick={() => void allowPermission(request.permission)}>{t("settings.appAllowPermission")}</Button>
                              : null}
                        </div>
                      </div>;
                    })}
          </div>
          {grantFailed && grantState ? <p className="settings-footnote" role="alert">{t("settings.appPermissionFailed")}</p> : null}
          <p className="settings-footnote">{t("settings.appPermissionsHelp")}</p>

          {isContainer ? <>
            <h3 className="section-title">{t("appNetwork.title")}</h3>
            <p className="settings-section-help">{t("settings.appServerNetworkHelp")}</p>
            <AppServerNetwork app={details} />
            <AppMemory app={details} />
          </> : null}

          {policy.advancedSettings ? <>
            <section aria-labelledby="app-settings-extended">
              <h3 id="app-settings-extended" className="section-title">{t("appSettings.extendedTitle")}</h3>
              <p className="settings-footnote">{t("appSettings.extendedEmpty")}</p>
            </section>
            {details.runtime === "container" ? <AppImageEnvironmentView app={details} /> : null}
            <AppStorage app={details} />
            <AppDataBrowser app={details} />
          </> : null}

          <h3 className="section-title">{t("settings.appDanger")}</h3>
          <div className="settings-group">
            {confirmUninstall
              ? <div className="setting">
                  <div className="copy"><strong>{t("settings.appUninstallConfirm")}</strong><p>{t("settings.appUninstallWarning")}</p></div>
                  <div className="visual app-management__actions">
                    <Button size="sm" disabled={uninstalling} onClick={() => setConfirmUninstall(false)}>{t("settings.appCancel")}</Button>
                    <Button size="sm" variant="danger" disabled={uninstalling} onClick={() => void uninstall()}>{uninstalling ? t("settings.appUninstalling") : t("settings.appUninstall")}</Button>
                  </div>
                </div>
              : <div className="setting">
                  <div className="copy"><strong>{t("settings.appUninstall")}</strong><p>{t("settings.appUninstallHelp")}</p></div>
                  <div className="visual"><Button size="sm" variant="danger" onClick={() => setConfirmUninstall(true)}>{t("settings.appUninstall")}</Button></div>
                </div>}
            {uninstallError ? <p className="settings-footnote" role="alert">{uninstallError}</p> : null}
          </div>
        </> : null}
      </> : null}

      {page === "logs" ? <>
        {details
          ? <AppLogsPanel app={app} details={details} inline />
          : <p role="alert">{t("settings.appMissing")}</p>}
      </> : null}
    </section>
  </>;
}

function formatUptime(seconds: number): string {
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return hours > 0 ? `${hours}h ${minutes}m` : `${minutes}m`;
}

function AboutSettings() {
  const { t } = useI18n();
  const { snapshot, mode, live } = useShell();
  const { theme } = useTheme();
  return <section className="display-settings">
    <SettingsHeading title={t("settings.system.about")} help={t("settings.system.aboutHelp")} back="/settings/system" />

    <div className="settings-group">
      <div className="setting about-identity">
        <span className="about-identity__mark" aria-hidden="true"><RumahlMark /></span>
        <div className="copy"><strong>{osName(Boolean(live?.demo))}</strong><p>{t("settings.system.tagline")}</p></div>
      </div>
    </div>

    <h3 className="section-title">{t("settings.system.session")}</h3>
    <div className="settings-group">
      <div className="setting setting--value"><div className="copy"><strong>{t("settings.system.user")}</strong></div><div className="visual"><span>{snapshot.user.displayName}</span></div></div>
      <div className="setting setting--value"><div className="copy"><strong>{t("settings.system.mode")}</strong></div><div className="visual"><span>{t(`mode.${mode}`)}</span></div></div>
      <div className="setting setting--value"><div className="copy"><strong>{t("settings.system.theme")}</strong></div><div className="visual"><span>{theme.name}</span></div></div>
    </div>

    <h3 className="section-title">{t("settings.system.legal")}</h3>
    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("settings.system.license")}</strong><p>{t("settings.system.licenseNotice")}</p></div>
        <div className="visual"><ButtonLink size="sm" href={APACHE_URL} target="_blank" rel="noreferrer noopener">{t("settings.system.licenseName")}<ExternalLinkIcon /></ButtonLink></div>
      </div>
    </div>

    <h3 className="section-title">{t("settings.system.links")}</h3>
    <Links />
  </section>;
}

function LicenseSettings() {
  const { t } = useI18n();
  return <section className="display-settings">
    <SettingsHeading title={t("settings.system.licenses")} help={t("settings.system.licensesHelp")} back="/settings/system" />

    <div className="settings-group">
      <div className="setting">
        <div className="copy"><strong>{t("settings.system.licenseName")}</strong><p>{t("settings.system.licenseNotice")}</p></div>
        <div className="visual"><ButtonLink size="sm" href={APACHE_URL} target="_blank" rel="noreferrer noopener">{t("settings.system.open")}<ExternalLinkIcon /></ButtonLink></div>
      </div>
    </div>

    <h3 className="section-title">{t("settings.system.thirdParty")}</h3>
    <div className="settings-group settings-nav">
      <NavRow href={SOURCE_URL} title={t("settings.system.component.glass")} subtitle={t("settings.system.component.glassLicense")} />
      <NavRow href={MOTION_URL} title={t("settings.system.component.motion")} subtitle={t("settings.system.mitLicense")} />
      <NavRow href={REACT_URL} title={t("settings.system.component.react")} subtitle={t("settings.system.mitLicense")} />
      <NavRow href={ROUTER_URL} title={t("settings.system.component.router")} subtitle={t("settings.system.mitLicense")} />
    </div>
    <p className="settings-footnote">{t("settings.system.thirdPartyHelp")}</p>

    <h3 className="section-title">{t("settings.system.links")}</h3>
    <Links />
  </section>;
}

function Links() {
  const { t } = useI18n();
  return <div className="settings-group settings-nav">
    <NavRow href={WEBSITE_URL} icon={<InfoIcon />} title={t("settings.system.website")} subtitle="rumahl.dev" />
    <NavRow href={SOURCE_URL} icon={<DocumentIcon />} title={t("settings.system.source")} subtitle="github.com/rumahl/rumahl" />
    <NavRow href={APACHE_URL} icon={<ExternalLinkIcon />} title={t("settings.system.license")} subtitle={t("settings.system.licenseName")} />
  </div>;
}

function NavRow({ to, href, icon, title, subtitle, alert }: {
  to?: string;
  href?: string;
  icon?: ReactNode;
  title: string;
  subtitle?: string;
  alert?: "warning" | "error" | undefined;
}) {
  const { t } = useI18n();
  const external = href !== undefined;
  const body = <>
    {icon ? <span className="settings-nav__icon rumahl-group__link-icon" aria-hidden="true">{icon}</span> : null}
    <span className="settings-nav__text rumahl-group__link-text"><strong>{title}</strong>{subtitle ? <small>{subtitle}</small> : null}</span>
    {alert ? <span className="settings-nav__alert" data-level={alert} role="img" aria-label={t("storage.low.indicator")} title={t("storage.low.indicator")}>!</span> : null}
    {external ? <ExternalLinkIcon className="settings-nav__ext" /> : <span className="settings-nav__chevron" aria-hidden="true">›</span>}
  </>;
  return external
    ? <a className="settings-nav__row rumahl-group__link" href={href} target="_blank" rel="noreferrer noopener">{body}</a>
    : <ShellLink className="settings-nav__row rumahl-group__link" to={to!}>{body}</ShellLink>;
}
