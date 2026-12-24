import { InfoIcon, SparkIcon, WarningTriangleIcon } from "../icons";
import { useI18n } from "../i18n";
import type { StoreAppInfoBox } from "../store/sources";
import { MarkdownDocument } from "./editor/markdown";

/** Compact AI marker used in Store cards and app detail headers. */
export function AiBadge({ compact = false }: { compact?: boolean }) {
  const { t } = useI18n();
  return (
    <span className="app-ai-badge" data-compact={compact ? "true" : undefined} title={t("store.aiBadgeHelp")}>
      <SparkIcon aria-hidden="true" />
      <span>{t("store.aiBadge")}</span>
    </span>
  );
}

/** Developer-authored info box shown alongside app details. */
export function AppInfoBox({ info }: { info: StoreAppInfoBox }) {
  const { t } = useI18n();
  const warning = info.tone === "warning";
  return (
    <div className="app-info-box" data-tone={warning ? "warning" : "info"} role="note" aria-label={t("store.developerInfo")}>
      <span className="app-info-box__icon" aria-hidden="true">
        {warning ? <WarningTriangleIcon /> : <InfoIcon />}
      </span>
      <div className="app-info-box__copy">
        <span className="app-info-box__eyebrow">{t("store.developerInfo")}</span>
        {info.title ? <h3>{info.title}</h3> : null}
        <MarkdownDocument source={info.body} className="store-markdown store-markdown--compact app-info-box__body" />
      </div>
    </div>
  );
}
