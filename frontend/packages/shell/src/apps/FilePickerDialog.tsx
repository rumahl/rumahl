import { useState } from "react";
import type { BridgeFilesAccess, BridgeFilesFile } from "@rumahl/contracts/bridge";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";
import { ExplorerDialog } from "./files/ExplorerDialog";
import type { Item } from "./files/types";
import { issueAppGrant } from "./client";
import type { InstalledApp } from "./client";

/** One pending picker request from an installed app. */
export interface FilePickerRequest {
  access: BridgeFilesAccess;
  resolve: (result: { files: BridgeFilesFile[] } | null) => void;
}

/**
 * The consent surface for app file access. The app asks for read or write
 * access; the user — never the app — picks the personal files, and only the
 * picked ids ever reach the app. A write consent survives the session only
 * after re-authentication, exactly like the OS mode raise.
 */
export function AppFilePickerDialog({ app, request, onDone }: {
  app: InstalledApp;
  request: FilePickerRequest;
  onDone: (result: { files: BridgeFilesFile[] } | null) => void;
}) {
  const { live } = useShell();
  const { t } = useI18n();
  const [validity, setValidity] = useState<"session" | "durable">("session");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [grantError, setGrantError] = useState(false);

  const needsPassword = request.access === "write" && validity === "durable";
  const grant = async (items: Item[]) => {
    const files = items.map(({ key: id, name, size }) => ({ id, name, size }));
    if (!live || busy || files.length === 0) return;
    if (needsPassword && password.length === 0) return;
    setBusy(true);
    setGrantError(false);
    try {
      await issueAppGrant(live.request, app, {
        permission: request.access === "read" ? "rumahl.files.read" : "rumahl.files.write",
        resources: files.map((file) => file.id),
        validity,
        ...(needsPassword ? { password } : {})
      }, new AbortController().signal);
      onDone({ files });
    } catch {
      setGrantError(true);
      setBusy(false);
    }
  };

  return <ExplorerDialog mode="grant" busy={busy} onClose={() => onDone(null)}
    title={t(request.access === "read" ? "filesBridge.pickRead" : "filesBridge.pickWrite")}
    application={app.title} description={t(request.access === "read" ? "filesBridge.pickReadHelp" : "filesBridge.pickWriteHelp", { title: app.title })}
    disabled={needsPassword && !password} onGrant={items => void grant(items)}
    error={grantError ? t("filesBridge.grantFailed") : undefined}>
    <fieldset className="files-picker__validity">
      <legend>{t("filesBridge.duration")}</legend>
      <label>
        <input type="radio" name="files-picker-validity" checked={validity === "session"} onChange={() => setValidity("session")} />
        {t("filesBridge.untilSession")}
      </label>
      <label>
        <input type="radio" name="files-picker-validity" checked={validity === "durable"} onChange={() => setValidity("durable")} />
        {t("filesBridge.untilRevoked")}
      </label>
      {needsPassword
        ? <input
            className="rumahl-input"
            type="password"
            value={password}
            maxLength={128}
            placeholder={t("filesBridge.password")}
            aria-label={t("filesBridge.password")}
            onChange={(event) => setPassword(event.target.value)}
          />
        : null}
    </fieldset>
  </ExplorerDialog>;
}
