import { browserProfile } from "../preferences/storage";
import { fetchStorePackage, type StoreAppEntry, type StoreDownloadProgress } from "../store/sources";
import type { MessageKey } from "@rumahl/ui/i18n/locales/en";
import type { ShellRequest } from "../snapshot-client";
import { importPackage, operationStageLabel, type AppOperation } from "./client";

type Translate = (key: MessageKey, parameters?: Readonly<Record<string, string | number>>) => string;

export type PackageInstallStatus =
  | { stage: "fetching" | "submitting"; download?: undefined }
  | { stage: "download"; download: StoreDownloadProgress }
  | { stage: "operation"; operationStage: string; operationDetail?: string | null; download?: undefined };

export function packageInstallLabel(t: Translate, status: PackageInstallStatus): string {
  switch (status.stage) {
    case "fetching": return t("store.installFetching");
    case "download": return t("store.installDownloading");
    case "submitting": return t("store.installSubmitting");
    case "operation":
      if (status.operationStage === "starting") {
        if (status.operationDetail?.startsWith("Waiting for the app to respond") ||
            status.operationDetail?.startsWith("Waiting for the app to start responding")) return t("install.waitingForApp");
        if (status.operationDetail === "Waiting for the app to start") return t("install.connectingApp");
        if (status.operationDetail === "App is responding" || status.operationDetail === "App runtime is ready") {
          return t("install.appReady");
        }
      }
      return operationStageLabel(t, status.operationStage);
  }
}

export async function installStorePackage(
  request: ShellRequest, entry: StoreAppEntry, signal: AbortSignal, action: "install" | "update",
  onStatus?: (status: PackageInstallStatus) => void,
  origin: "store" | "system-store" = entry.system ? "system-store" : "store",
) {
  onStatus?.({ stage: "fetching" });
  const files = await fetchStorePackage(request, entry, signal,
    onStatus ? (download) => onStatus({ stage: "download", download }) : undefined);
  onStatus?.({ stage: "submitting" });
  return importPackage(request, files, browserProfile().id, signal, origin, false, {
    action,
    onUpdate: (operation) => { if (operation.state === "running") onStatus?.({ stage: "operation", operationStage: operation.stage, operationDetail: operation.detail }); },
  });
}


const DEVICE_STEPS = ["queued", "staging", "verifying", "preparing", "starting", "finalizing"];

export function packageInstallStep(status: PackageInstallStatus): number | undefined {
  if (status.stage !== "operation") return undefined;
  const index = DEVICE_STEPS.indexOf(status.operationStage);
  return index < 0 ? undefined : index + 1;
}

export const PACKAGE_INSTALL_STEPS = DEVICE_STEPS.length;

export function previousInstallRemaining(history: readonly AppOperation[], appId: string, stage: string): number | undefined {
  const values = history.flatMap((operation) => {
    if (operation.appId !== appId || operation.state !== "succeeded" ||
        (operation.action !== "install" && operation.action !== "update") || operation.finishedAt === null) return [];
    const start = operation.log.find((entry) => entry.stage === stage)?.at;
    const seconds = start === undefined ? 0 : operation.finishedAt - start;
    return seconds > 0 ? [seconds] : [];
  }).slice(0, 5).sort((a, b) => a - b);
  return values[Math.floor(values.length / 2)];
}
