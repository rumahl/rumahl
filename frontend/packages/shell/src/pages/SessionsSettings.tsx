import { useEffect, useRef, useState } from "react";
import { Button } from "../components/Button";
import { LoadingStatus } from "../components/LoadingStatus";
import { SettingsHeading } from "../components/SettingsHeading";
import { useI18n } from "../i18n";
import {
  listAdminSessions,
  listUserSessions,
  revokeAdminSession,
  revokeUserSession,
  type AdminSession,
} from "../admin/api";
import { describeSessionDevice, type SessionDeviceKind } from "../admin/session-device";

function DeviceGlyph({ kind }: { kind: SessionDeviceKind }) {
  if (kind === "iphone" || kind === "ipad" || kind === "android") {
    const tablet = kind === "ipad";
    return <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <rect x={tablet ? "4.5" : "7"} y="2.5" width={tablet ? "15" : "10"} height="19" rx={tablet ? "2.2" : "2.4"} />
      {tablet ? <path d="M19.5 17.5h.01" /> : <path d="M12 18.5h.01" />}
    </svg>;
  }
  if (kind === "windows" || kind === "mac" || kind === "linux" || kind === "chromeos") {
    return <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8M12 16v4" />
    </svg>;
  }
  return <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <circle cx="12" cy="12" r="8.5" />
    <path d="M3.8 9h16.4M3.8 15h16.4M12 3.5c2.4 2.4 3.6 5.2 3.6 8.5s-1.2 6.1-3.6 8.5c-2.4-2.4-3.6-5.2-3.6-8.5S9.6 5.9 12 3.5Z" />
  </svg>;
}

function useSessionList(load: () => Promise<AdminSession[]>) {
  const [sessions, setSessions] = useState<AdminSession[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const loader = useRef(load);
  loader.current = load;
  useEffect(() => {
    let active = true;
    setError(null);
    void loader.current().then(
      (next) => { if (active) setSessions(next); },
      () => { if (active) setError("load"); },
    );
    return () => { active = false; };
  }, [revision]);
  return { sessions, error, reload: () => setRevision((value) => value + 1) };
}

function SessionRows({ sessions, error, busyId, onRevoke, showAccount }: {
  sessions: AdminSession[] | null;
  error: string | null;
  busyId: string | null;
  onRevoke: (session: AdminSession) => Promise<void>;
  showAccount: boolean;
}) {
  const { t, locale } = useI18n();
  const time = (seconds: number) => new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" }).format(new Date(seconds * 1000));
  if (error) return <p className="settings-footnote" role="alert">{t("admin.error.load" as Parameters<typeof t>[0])}</p>;
  if (sessions === null) return <LoadingStatus className="loading-status--inline" label={t("admin.loading")} />;
  const active = sessions.filter((session) => session.active);
  const revoked = sessions.filter((session) => !session.active);
  if (active.length === 0 && revoked.length === 0) return <p>{showAccount ? t("settings.account.sessionsEmpty") : t("admin.sessions.empty")}</p>;
  const row = (session: AdminSession) => {
    const info = describeSessionDevice(session.userAgent);
    const browser = info.browser ? `${info.browser}${info.browserVersion ? ` ${info.browserVersion}` : ""}` : t("admin.sessions.unknownBrowser");
    const operatingSystem = info.os ? `${info.os}${info.osVersion ? ` ${info.osVersion}` : ""}` : "";
    const deviceLabel = info.device || operatingSystem || t("admin.sessions.unknownDevice");
    return <div className="admin-session-row session-row" key={session.sessionId}>
      <div className="admin-session__identity">
        <span className="admin-session__deviceIcon" data-kind={info.kind} aria-hidden="true"><DeviceGlyph kind={info.kind} /></span>
        <div className="admin-session__deviceCopy">
          <strong>
            {showAccount
              ? (session.current ? t("settings.account.currentSession") : t("settings.account.otherSession"))
              : (session.displayName || `@${session.username}`)}
            {session.current && !showAccount ? <span className="updates-app-kind">{t("settings.account.currentSession")}</span> : null}
          </strong>
          <span className="admin-session__device">{deviceLabel} · {browser}</span>
          <small>{showAccount ? session.sessionId : `@${session.username} · ${session.sessionId}`}</small>
        </div>
      </div>
      <dl className="admin-session__client">
        <div>
          <dt>{t("admin.sessions.device")}</dt>
          <dd>{deviceLabel}{operatingSystem && operatingSystem !== deviceLabel ? ` · ${operatingSystem}` : ""}</dd>
        </div>
        <div>
          <dt>{t("admin.sessions.browser")}</dt>
          <dd>{browser}</dd>
        </div>
        <div>
          <dt>{t("admin.sessions.ip")}</dt>
          <dd>{session.ipAddress ? <code>{session.ipAddress}</code> : "—"}</dd>
        </div>
        <div>
          <dt>{t("admin.sessions.mac")}</dt>
          <dd>{session.macAddress ? <code>{session.macAddress}</code> : "—"}</dd>
        </div>
      </dl>
      <div className="admin-session__times">
        <span>{t("admin.sessions.lastSeen")}: {time(session.lastSeenAt)}</span>
        <span>{t("admin.sessions.expires")}: {time(session.expiresAt)}</span>
      </div>
      <span className={`admin-status admin-status--${session.active ? "active" : "revoked"}`}>{session.active ? t("admin.sessions.active") : t("admin.sessions.revoked")}</span>
      <Button
        size="sm"
        variant="danger"
        loading={busyId === session.sessionId}
        disabled={!session.active || Boolean(session.current) || Boolean(busyId)}
        onClick={() => void onRevoke(session)}
      >{t("admin.sessions.revoke")}</Button>
    </div>;
  };
  return <>
    {active.length === 0 ? <p>{showAccount ? t("settings.account.sessionsEmpty") : t("admin.sessions.empty")}</p> : active.map(row)}
    {revoked.length > 0 ? <details className="session-history">
      <summary>{revoked.length === 1 ? t("admin.sessions.revokedCountOne") : t("admin.sessions.revokedCount", { count: revoked.length })}</summary>
      {revoked.map(row)}
    </details> : null}
  </>;
}

/** Signed-in account's own browser sessions, reached from Account settings. */
export function AccountSessionsSettings() {
  const { t } = useI18n();
  const list = useSessionList(listUserSessions);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [actionError, setActionError] = useState(false);
  const revoke = async (session: AdminSession) => {
    if (busyId) return;
    setBusyId(session.sessionId);
    setActionError(false);
    try {
      await revokeUserSession(session.sessionId);
      list.reload();
    } catch {
      setActionError(true);
    } finally {
      setBusyId(null);
    }
  };
  return <section className="display-settings admin-settings session-settings">
    <SettingsHeading title={t("settings.account.sessions")} help={t("settings.account.sessionsHelp")} back="/settings/account" />
    <div className="settings-group admin-list">
      <SessionRows sessions={list.sessions} error={list.error} busyId={busyId} onRevoke={revoke} showAccount />
      {actionError ? <p className="settings-footnote" role="alert">{t("settings.account.revokeFailed")}</p> : null}
    </div>
  </section>;
}

/** Administrator view of every account's sessions, reached from Users. */
export function AdminSessionsSettings() {
  const { t } = useI18n();
  const list = useSessionList(listAdminSessions);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [actionError, setActionError] = useState(false);
  const revoke = async (session: AdminSession) => {
    if (busyId) return;
    setBusyId(session.sessionId);
    setActionError(false);
    try {
      await revokeAdminSession(session.sessionId);
      list.reload();
    } catch {
      setActionError(true);
    } finally {
      setBusyId(null);
    }
  };
  return <section className="display-settings admin-settings session-settings">
    <SettingsHeading title={t("admin.sessions.title")} help={t("admin.sessions.help")} back="/settings/admin/users" />
    <div className="settings-group admin-list">
      <SessionRows sessions={list.sessions} error={list.error} busyId={busyId} onRevoke={revoke} showAccount={false} />
      {actionError ? <p className="settings-footnote" role="alert">{t("admin.error.revoke")}</p> : null}
    </div>
  </section>;
}
