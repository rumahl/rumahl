import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { useShell } from "../shell/ShellContext";

type FirmwareState = "enabled" | "disabled" | "unavailable";
type ImageState = "unsigned" | "signed" | "enforcing";

interface SecurityState {
  firmware: FirmwareState;
  image: ImageState;
  certificate: boolean;
}

function parse(value: unknown): SecurityState | null {
  if (!value || typeof value !== "object") return null;
  const raw = value as Record<string, unknown>;
  const secure = raw.secureBoot;
  if (!secure || typeof secure !== "object") return null;
  const fields = secure as Record<string, unknown>;
  const firmware = fields.firmware === "enabled" || fields.firmware === "disabled"
    ? fields.firmware
    : "unavailable";
  const image = fields.image === "signed" || fields.image === "enforcing"
    ? fields.image
    : "unsigned";
  return { firmware, image, certificate: fields.certificate === true };
}

/** Read-only Secure Boot state: firmware setting and whether this image's boot
 *  chain was signed. The page cannot change either. */
export function SecureBootStatus() {
  const { t } = useI18n();
  const { live } = useShell();
  const [state, setState] = useState<SecurityState | null>(null);

  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    live.request("/api/v1/shell/security", {
      cache: "no-store",
      credentials: "same-origin",
      headers: { Accept: "application/json" },
      signal: controller.signal
    })
      .then((response) => response.ok ? response.json() : null)
      .then((value) => setState(parse(value)))
      .catch(() => { /* older platforms do not expose this route */ });
    return () => controller.abort();
  }, [live]);

  if (!state) return null;

  return <div className="setting setting--value">
    <div className="copy">
      <strong>{t("settings.system.secureBoot")}</strong>
      <p>{t(`settings.system.secureBoot.help.${state.image}`)}</p>
    </div>
    <div className="visual">
      <span>{t(`settings.system.secureBoot.firmware.${state.firmware}`)}</span>
    </div>
  </div>;
}
