import { useI18n } from "../i18n";
import { InstallProgress } from "../components/InstallProgress";
import { formatBytes } from "../pages/system-settings-parts";
import { useAppCatalog } from "./AppCatalog";
import { PACKAGE_INSTALL_STEPS, packageInstallLabel, packageInstallStep, previousInstallRemaining, type PackageInstallStatus } from "./install-status";

export function PackageInstallProgress({ status, appId, title }: {
  status: PackageInstallStatus;
  appId?: string | null;
  title?: string;
}) {
  const { t, locale } = useI18n();
  const { history } = useAppCatalog();
  const label = packageInstallLabel(t, status);
  const download = status.download;
  const step = packageInstallStep(status);
  const expectedSeconds = status.stage === "operation" && appId
    ? previousInstallRemaining(history, appId, status.operationStage) : undefined;
  const stageStart = status.stage === "operation" && appId
    ? history.find((operation) => operation.appId === appId && operation.state === "running" &&
      operation.stage === status.operationStage)?.log.find((entry) => entry.stage === status.operationStage)?.at
    : undefined;
  const amount = download
    ? download.total
      ? t("store.installDownloadAmount", { received: formatBytes(locale, download.received), total: formatBytes(locale, download.total) })
      : t("updates.downloadReceived", { received: formatBytes(locale, download.received) })
    : undefined;
  return <InstallProgress title={title ? `${title} · ${label}` : label} detail={amount}
    phaseKey={status.stage === "operation" ? status.operationStage : status.stage}
    {...(download?.total ? { value: download.received, max: download.total } : {})}
    {...(step === undefined ? {} : { step, steps: PACKAGE_INSTALL_STEPS })}
    {...(stageStart === undefined ? {} : { phaseStartedAt: stageStart * 1000 })}
    {...(expectedSeconds === undefined ? {} : { expectedSeconds })} />;
}
