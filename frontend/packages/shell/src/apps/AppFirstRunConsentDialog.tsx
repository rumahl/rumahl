import { useState } from "react";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { RumahlModal } from "../components/RumahlDialog";
import { Button } from "../components/Button";
import { issueAppGrant, type AppPermissionRequestInfo, type InstalledApp } from "./client";
import { permissionDescription, permissionLabel } from "./permissions";

/** First-launch confirmation for the permissions an app marks as required. */
export function AppFirstRunConsentDialog({ app, requests, onDone }: {
  app: InstalledApp;
  requests: readonly AppPermissionRequestInfo[];
  onDone: (granted: boolean) => void;
}) {
  const { live } = useShell();
  const { t } = useI18n();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  const allow = async () => {
    if (!live || busy) return;
    setBusy(true);
    setFailed(false);
    try {
      for (const request of requests) {
        await issueAppGrant(live.request, app, {
          permission: request.permission,
          resources: [],
          validity: "durable",
        }, new AbortController().signal);
      }
      onDone(true);
    } catch {
      setFailed(true);
      setBusy(false);
    }
  };

  return <RumahlModal
    open
    onClose={() => { if (!busy) onDone(false); }}
    title={t("permissionBridge.firstRunTitle", { app: app.title })}
    application={app.title}
    closeLabel={t("permissionBridge.close")}
    description={t("permissionBridge.firstRunHelp", { app: app.title })}
    actions={<>
      <Button variant="ghost" type="button" disabled={busy} onClick={() => onDone(false)}>
        {t("permissionBridge.decline")}
      </Button>
      <Button variant="primary" type="button" loading={busy} onClick={() => void allow()}>
        {t("permissionBridge.firstRunAllow")}
      </Button>
    </>}
  >
    <ul className="first-run-permissions">
      {requests.map((request) => <li key={request.permission} data-permission={request.permission}>
        <strong>{permissionLabel(t, request.permission)}</strong>
        {permissionDescription(t, request.permission) ? <p>{permissionDescription(t, request.permission)}</p> : null}
        {request.reason ? <small>{request.reason}</small> : null}
      </li>)}
    </ul>
    <p className="permission-consent__reason-title">{t("permissionBridge.warning")}</p>
    {failed ? <p role="alert">{t("permissionBridge.failed")}</p> : null}
  </RumahlModal>;
}
