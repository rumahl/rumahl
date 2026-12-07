import { useSyncExternalStore } from "react";
import type { ShellRequest } from "../snapshot-client";
import { browserProfile } from "../preferences/storage";
import { showToast } from "../shell/toasts";
import { CATALOG_REFRESH_EVENT } from "./AppCatalog";
import {
  cancelPackageInstall,
  confirmPackageInstall,
  fetchActiveInstalls,
  fetchInstallJob,
  startPackageInstall,
  type InstallJobView,
  type PackageFile,
  type PackagePreviewResponse
} from "./client";
import { type StoreAppEntry } from "../store/sources";

/**
 * Client side of the OS install jobs.
 *
 * The platform owns the install: this module only starts a job, polls its
 * progress and exposes it to the store, desktop and launcher. Closing the
 * store window or reloading the shell does not abort anything; the job list is
 * re-attached from the platform on the next start.
 */
export type InstallPhase = "preparing" | "needs-consent" | "installing" | "done" | "error";

export interface InstallJob {
  key: string;
  jobId: string;
  appId: string;
  title: string;
  version: string;
  phase: InstallPhase;
  percent: number;
  update: boolean;
  error?: string | undefined;
  certificate?: { host: string; fingerprint: string } | undefined;
  consent?: { files: readonly PackageFile[]; preview: PackagePreviewResponse } | undefined;
}

export interface InstallMessages {
  done: string;
  failed: string;
  changed: string;
  unsupported: (reason: string | null) => string;
}

interface StartOptions {
  request: ShellRequest;
  entry: StoreAppEntry;
  update?: boolean;
  shareServices?: boolean;
  messages: InstallMessages;
}

interface PersistedJob {
  jobId: string;
  key: string;
  appId: string;
  title: string;
  version: string;
  update: boolean;
  done: string;
  failed: string;
  changed: string;
  unsupported: string;
}

const STORAGE_KEY = "rumahl.store.installs.v1";
const POLL_INTERVAL = 700;

const jobs = new Map<string, InstallJob>();
const messages = new Map<string, { done: string; failed: string; changed: string; unsupported: string }>();
const requests = new Map<string, ShellRequest>();
const files = new Map<string, readonly PackageFile[]>();
const timers = new Map<string, number>();
let snapshot: readonly InstallJob[] = [];
const listeners = new Set<() => void>();

function publish(): void {
  snapshot = [...jobs.values()];
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function useInstallJobs(): readonly InstallJob[] {
  return useSyncExternalStore(subscribe, () => snapshot, () => snapshot);
}

export function installJobFor(key: string): InstallJob | undefined {
  return snapshot.find((job) => job.key === key);
}

export function isAppInstalling(appId: string): boolean {
  return snapshot.some((job) => job.appId === appId && (job.phase === "preparing" || job.phase === "installing"));
}

function persist(): void {
  try {
    const items: PersistedJob[] = [];
    for (const job of jobs.values()) {
      const text = messages.get(job.key);
      if (!job.jobId || !text || job.phase === "done") continue;
      items.push({
        jobId: job.jobId,
        key: job.key,
        appId: job.appId,
        title: job.title,
        version: job.version,
        update: job.update,
        done: text.done,
        failed: text.failed,
        changed: text.changed,
        unsupported: text.unsupported
      });
    }
    localStorage.setItem(STORAGE_KEY, JSON.stringify(items));
  } catch { /* the job still runs in the OS; only re-attach is lost */ }
}

function readPersisted(): PersistedJob[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is PersistedJob => Boolean(item) && typeof item === "object"
      && typeof (item as PersistedJob).jobId === "string"
      && typeof (item as PersistedJob).key === "string"
      && typeof (item as PersistedJob).appId === "string"
      && typeof (item as PersistedJob).title === "string");
  } catch {
    return [];
  }
}

function phaseOf(view: InstallJobView): InstallPhase {
  switch (view.state) {
    case "consent-required": return "needs-consent";
    case "installing": return "installing";
    case "done": return "done";
    case "failed": return "error";
    // queued, downloading and verifying are all "preparing" from the UI view,
    // but keep the real percentage from the OS.
    default: return "preparing";
  }
}

function settle(job: InstallJob): void {
  const timer = window.setTimeout(() => {
    if (jobs.get(job.key)?.jobId === job.jobId) {
      jobs.delete(job.key);
      messages.delete(job.key);
      requests.delete(job.key);
      files.delete(job.key);
      publish();
      persist();
    }
  }, 8000);
  timers.set(job.key, timer);
}

function stopPolling(key: string): void {
  const timer = timers.get(key);
  if (timer !== undefined) window.clearTimeout(timer);
  timers.delete(key);
}

function schedule(request: ShellRequest, key: string, jobId: string): void {
  stopPolling(key);
  const tick = async () => {
    const current = jobs.get(key);
    if (!current || current.jobId !== jobId) return;
    try {
      const view = await fetchInstallJob(request, jobId, new AbortController().signal);
      apply(view, key);
      if (view.state === "done" || view.state === "failed") return;
    } catch {
      // Transient poll failures keep the job and retry.
    }
    timers.set(key, window.setTimeout(() => void tick(), POLL_INTERVAL));
  };
  timers.set(key, window.setTimeout(() => void tick(), POLL_INTERVAL));
}

function apply(view: InstallJobView, key: string): void {
  const job = jobs.get(key);
  if (!job) return;
  const text = messages.get(key);
  const phase = phaseOf(view);
  const next: InstallJob = {
    ...job,
    appId: view.appId || job.appId,
    title: view.title || job.title,
    version: view.version || job.version,
    phase,
    percent: view.percent,
    consent: view.state === "consent-required" && view.preview
      ? { files: files.get(key) ?? [], preview: view.preview }
      : undefined,
    certificate: undefined
  };
  jobs.set(key, next);
  publish();
  if (view.state === "done") {
    persist();
    window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
    showToast({ title: next.title, message: text?.done ?? "Installed.", variant: "success" });
    stopPolling(key);
    settle(next);
  } else if (view.state === "failed") {
    if (view.error === "certificate" && view.certificate) {
      // The package host is not trusted yet: keep the job so the store can
      // show the certificate dialog; a fresh install retries after trusting.
      jobs.set(key, { ...next, phase: "error", error: "certificate", certificate: view.certificate });
      publish();
      stopPolling(key);
      return;
    }
    persist();
    showToast({
      title: next.title,
      message: view.error === "consent-required"
        ? (text?.changed ?? "The package changed.")
        : (text?.failed ?? "The install failed."),
      variant: "error"
    });
    stopPolling(key);
    settle(next);
  } else if (view.state !== "consent-required") {
    persist();
  }
}

/** Starts an OS-owned install for a store entry and polls its progress. */
export function startStoreInstall({ request, entry, update = false, shareServices = true, messages: text }: StartOptions): void {
  const key = `${entry.sourceId}:${entry.id}`;
  const running = jobs.get(key);
  if (running && (running.phase === "preparing" || running.phase === "installing")) return;
  if (running?.certificate) jobs.delete(key);

  const resolved: InstallMessages = text;
  messages.set(key, {
    done: resolved.done,
    failed: resolved.failed,
    changed: resolved.changed,
    unsupported: resolved.unsupported(null)
  });
  requests.set(key, request);
  const placeholder: InstallJob = {
    key,
    jobId: "",
    appId: entry.id,
    title: entry.title,
    version: entry.version,
    phase: "preparing",
    percent: 0,
    update,
    consent: undefined,
    certificate: undefined
  };
  jobs.set(key, placeholder);
  publish();

  void (async () => {
    try {
      // The OS downloads the package itself; the shell only passes the URL.
      const view = await startPackageInstall(request, {
        device: browserProfile().id,
        packageUrl: entry.packageUrl,
        expectedId: entry.id,
        title: entry.title,
        version: entry.version,
        origin: "store",
        shareServices: update ? false : shareServices
      }, new AbortController().signal);
      const current = jobs.get(key);
      if (!current) return;
      jobs.set(key, { ...current, jobId: view.id });
      persist();
      apply(view, key);
      if (view.state !== "done" && view.state !== "failed") schedule(request, key, view.id);
    } catch {
      const job = jobs.get(key);
      if (!job) return;
      jobs.set(key, { ...job, phase: "error", error: "failed" });
      publish();
      showToast({ title: job.title, message: messages.get(key)?.failed ?? "The install failed.", variant: "error" });
      settle(job);
    }
  })();
}

/** Confirms the preview of a parked OS job (native/container packages). */
export function confirmStoreInstall(key: string, allowUnsigned = false): void {
  const job = jobs.get(key);
  const request = requests.get(key);
  if (!job || !request || job.phase !== "needs-consent" || !job.jobId) return;
  const current = job;
  jobs.set(key, { ...current, phase: "installing", percent: 30, consent: undefined });
  publish();
  void (async () => {
    try {
      const view = await confirmPackageInstall(request, current.jobId, allowUnsigned, new AbortController().signal);
      apply(view, key);
      if (view.state !== "done" && view.state !== "failed") schedule(request, key, current.jobId);
    } catch {
      jobs.set(key, { ...current, phase: "error", error: "failed" });
      publish();
      settle(current);
    }
  })();
}

/** Cancels (or forgets) a job without installing it. */
export function dismissStoreInstall(key: string): void {
  const job = jobs.get(key);
  const request = requests.get(key);
  stopPolling(key);
  jobs.delete(key);
  messages.delete(key);
  requests.delete(key);
  files.delete(key);
  publish();
  persist();
  if (job?.jobId && request && job.phase !== "done" && job.phase !== "error") {
    void cancelPackageInstall(request, job.jobId, new AbortController().signal).catch(() => {});
  }
}

/** Re-attaches to OS jobs after a shell reload or a fresh login. */
export function resumeStoreInstalls(request: ShellRequest): void {
  const persisted = readPersisted();
  if (persisted.length === 0) return;
  void (async () => {
    let active: InstallJobView[];
    try {
      active = await fetchActiveInstalls(request, new AbortController().signal);
    } catch {
      // Keep the persisted ids; the next reload tries again.
      return;
    }
    const byId = new Map(active.map((view) => [view.id, view]));
    for (const entry of persisted) {
      if (jobs.has(entry.key)) continue;
      const view = byId.get(entry.jobId);
      if (!view) {
        // Finished while the shell was gone: drop it and refresh the catalog.
        try {
          const finished = await fetchInstallJob(request, entry.jobId, new AbortController().signal);
          if (finished.state === "done") window.dispatchEvent(new Event(CATALOG_REFRESH_EVENT));
        } catch { /* gone */ }
        continue;
      }
      messages.set(entry.key, {
        done: entry.done,
        failed: entry.failed,
        changed: entry.changed,
        unsupported: entry.unsupported
      });
      requests.set(entry.key, request);
      jobs.set(entry.key, {
        key: entry.key,
        jobId: view.id,
        appId: view.appId || entry.appId,
        title: view.title || entry.title,
        version: view.version || entry.version,
        phase: phaseOf(view),
        percent: view.percent,
        update: entry.update,
        consent: undefined,
        certificate: undefined
      });
      files.set(entry.key, []);
      apply(view, entry.key);
      schedule(request, entry.key, view.id);
    }
    publish();
  })();
}

export function retryStoreInstall(key: string, entry: StoreAppEntry): void {
  const request = requests.get(key);
  const text = messages.get(key);
  const update = jobs.get(key)?.update ?? false;
  if (!request || !text) return;
  dismissStoreInstall(key);
  startStoreInstall({
    request,
    entry,
    update,
    messages: {
      done: text.done,
      failed: text.failed,
      changed: text.changed,
      unsupported: () => text.unsupported
    }
  });
}
