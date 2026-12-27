import { useI18n } from "../i18n";
import type { StoreSourceKind } from "./sources";

/** Provenance label for a configured source: official store or community store. */
export function SourceKindTag({ kind, className }: { kind: StoreSourceKind; className?: string }) {
  const { t } = useI18n();
  return <span className={className ? `store-kind ${className}` : "store-kind"} data-kind={kind}>
    {kind === "official" ? t("store.officialStore") : t("store.communityStore")}
  </span>;
}
