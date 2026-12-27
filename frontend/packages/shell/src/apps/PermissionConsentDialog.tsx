import { useState } from "react";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { RumahlModal } from "../components/RumahlDialog";
import { Button } from "../components/Button";
import { issueAppGrant, type InstalledApp } from "./client";
import { permissionLabel, permissionDescription } from "./permissions";

/** One pending OS permission prompt from an installed app. */
export interface PermissionConsentRequest {
  permission: string;
  reason?: string;
  resolve: (result: { granted: boolean; validity?: "session" | "durable" }) => void;
}

export { permissionLabel } from "./permissions";

/** The OS consent surface for manifest-declared permissions beyond the file picker. */
export function PermissionConsentDialog({ app, request, onDone }: {
  app: InstalledApp;
  request: PermissionConsentRequest;
  onDone: (result: { granted: boolean; validity?: "session" | "durable" }) => void;
}) {
  const { live } = useShell();
  const { t } = useI18n();
  const [busy, setBusy] = useState<"session" | "durable" | null>(null);
  const [failed, setFailed] = useState(false);
  const label = permissionLabel(t, request.permission);

  const allow = async (validity: "session" | "durable") => {
    if (!live || busy) return;
    setBusy(validity);
    setFailed(false);
    try {
      await issueAppGrant(live.request, app, {
        permission: request.permission,
        resources: [],
        validity
      }, new AbortController().signal);
      onDone({ granted: true, validity });
    } catch {
      setFailed(true);
      setBusy(null);
    }
  };

  return <RumahlModal
    open
    onClose={() => onDone({ granted: false })}
    title={t("permissionBridge.title", { permission: label })}
    application={app.title}
    closeLabel={t("permissionBridge.close")}
    description={t("permissionBridge.help", { title: app.title, permission: label })}
    actions={<>
      <Button variant="ghost" type="button" disabled={busy !== null} onClick={() => onDone({ granted: false })}>
        {t("permissionBridge.decline")}
      </Button>
      <Button variant="secondary" type="button" disabled={busy !== null} onClick={() => void allow("session")}>
        {t("permissionBridge.session")}
      </Button>
      <Button variant="primary" type="button" disabled={busy !== null} onClick={() => void allow("durable")}>
        {t("permissionBridge.always")}
      </Button>
    </>}
  >
    <dl className="net-consent">
      <dt>{t("permissionBridge.permission")}</dt>
      <dd>{label}</dd>
      <dt>{t("netBridge.app")}</dt>
      <dd>{app.title}</dd>
    </dl>
    {permissionDescription(t, request.permission) ? <p className="permission-consent__reason">{permissionDescription(t, request.permission)}</p> : null}
    {request.reason ? <>
      <p className="permission-consent__reason-title">{t("permissionBridge.reason")}</p>
      <p className="permission-consent__reason">{request.reason}</p>
    </> : null}
    <p>{t("permissionBridge.warning")}</p>
    {failed ? <p role="alert">{t("permissionBridge.failed")}</p> : null}
  </RumahlModal>;
}
