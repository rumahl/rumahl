import { beforeEach, describe, expect, test, vi } from "vitest";
import type { ShellRequest } from "../snapshot-client";
import type { InstallJobView } from "./client";
import type { StoreAppEntry } from "../store/sources";

const mocks = vi.hoisted(() => ({
  startPackageInstall: vi.fn(),
  fetchInstallJob: vi.fn(),
  confirmPackageInstall: vi.fn(),
  cancelPackageInstall: vi.fn(),
  fetchActiveInstalls: vi.fn(),
  fetchStorePackage: vi.fn(),
  showToast: vi.fn()
}));

vi.mock("./client", async (importOriginal) => {
  const actual = (await importOriginal()) as Record<string, unknown>;
  return {
    ...actual,
    startPackageInstall: (...args: unknown[]) => mocks.startPackageInstall(...args),
    fetchInstallJob: (...args: unknown[]) => mocks.fetchInstallJob(...args),
    confirmPackageInstall: (...args: unknown[]) => mocks.confirmPackageInstall(...args),
    cancelPackageInstall: (...args: unknown[]) => mocks.cancelPackageInstall(...args),
    fetchActiveInstalls: (...args: unknown[]) => mocks.fetchActiveInstalls(...args)
  };
});

vi.mock("../store/sources", async (importOriginal) => {
  const actual = (await importOriginal()) as Record<string, unknown>;
  return { ...actual, fetchStorePackage: (...args: unknown[]) => mocks.fetchStorePackage(...args) };
});

vi.mock("../shell/toasts", () => ({ showToast: (...args: unknown[]) => mocks.showToast(...args), dismissToast: vi.fn() }));
vi.mock("../preferences/storage", () => ({ browserProfile: () => ({ id: "device", persistence: "local" }) }));
vi.mock("./AppCatalog", () => ({ CATALOG_REFRESH_EVENT: "rumahl:catalog-refresh" }));

import { confirmStoreInstall, dismissStoreInstall, installJobFor, startStoreInstall } from "./install-queue";

const request = (() => Promise.reject(new Error("unused"))) as unknown as ShellRequest;

const entry: StoreAppEntry = {
  sourceId: "https://store.example/index.json",
  sourceName: "Example",
  id: "com.example.notes",
  title: "Notes",
  version: "1.1.0",
  summary: "",
  publisher: "Example",
  developer: "Example",
  signed: true,
  packageUrl: "https://store.example/notes.json",
  sourceUrl: null,
  categories: [],
  iconUrl: null,
  screenshots: [],
  rating: null,
  downloads: null,
  featured: false,
  permissions: [],
  fullAccess: false,
  lifecycle: "on-demand"
};
const key = `${entry.sourceId}:${entry.id}`;
const messages = { done: "done", failed: "failed", changed: "changed", unsupported: () => "unsupported" };

function preview(runtime: "web" | "container") {
  return {
    preview: {
      appId: entry.id,
      title: entry.title,
      version: entry.version,
      publisherId: "com.example",
      signingKeyId: "key",
      signed: true,
      manifestSha256: "a".repeat(64),
      runtime,
      lifecycle: "on-demand" as const,
      installable: true,
      validationError: null,
      permissions: [],
      settings: [],
      container: null,
      native: null,
      fileCount: 1,
      totalBytes: 1,
      warnings: []
    },
    token: runtime === "web" ? "" : "token"
  };
}

function view(overrides: Partial<InstallJobView>): InstallJobView {
  return {
    id: "install-1",
    appId: entry.id,
    title: entry.title,
    version: entry.version,
    state: "installing",
    percent: 45,
    error: null,
    preview: null,
    certificate: null,
    ...overrides
  };
}

describe("OS install jobs", () => {
  beforeEach(() => {
    dismissStoreInstall(key);
    localStorage.clear();
    mocks.startPackageInstall.mockReset();
    mocks.fetchInstallJob.mockReset();
    mocks.confirmPackageInstall.mockReset();
    mocks.cancelPackageInstall.mockReset();
    mocks.cancelPackageInstall.mockResolvedValue(undefined);
    mocks.fetchActiveInstalls.mockReset();
    mocks.fetchStorePackage.mockReset();
    mocks.showToast.mockReset();
    mocks.fetchStorePackage.mockResolvedValue([{ path: "package.json", content: "" }]);
  });

  test("starts the job in the OS and reports completion", async () => {
    mocks.startPackageInstall.mockResolvedValue(view({ state: "installing", percent: 30 }));
    mocks.fetchInstallJob.mockResolvedValue(view({ state: "done", percent: 100 }));

    startStoreInstall({ request, entry, messages });
    expect(installJobFor(key)?.phase).toBe("preparing");

    await vi.waitFor(() => expect(mocks.startPackageInstall).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(installJobFor(key)?.phase).toBe("done"), { timeout: 5000 });
    expect(mocks.showToast).toHaveBeenCalledWith(expect.objectContaining({ message: "done", variant: "success" }));
  });

  test("parks a container package until the OS job is confirmed", async () => {
    mocks.startPackageInstall.mockResolvedValue(view({ state: "consent-required", percent: 24, preview: preview("container") }));
    mocks.confirmPackageInstall.mockResolvedValue(view({ state: "installing", percent: 30 }));
    mocks.fetchInstallJob.mockResolvedValue(view({ state: "done", percent: 100 }));

    startStoreInstall({ request, entry, messages });
    await vi.waitFor(() => expect(installJobFor(key)?.phase).toBe("needs-consent"), { timeout: 5000 });
    expect(installJobFor(key)?.consent?.preview.token).toBe("token");

    confirmStoreInstall(key);
    await vi.waitFor(() => expect(mocks.confirmPackageInstall).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(installJobFor(key)?.phase).toBe("done"), { timeout: 5000 });
  });

  test("surfaces a failed OS job", async () => {
    mocks.startPackageInstall.mockResolvedValue(view({ state: "installing", percent: 30 }));
    mocks.fetchInstallJob.mockResolvedValue(view({ state: "failed", percent: 0, error: "denied" }));

    startStoreInstall({ request, entry, messages });
    await vi.waitFor(() => expect(installJobFor(key)?.phase).toBe("error"), { timeout: 5000 });
    expect(mocks.showToast).toHaveBeenCalledWith(expect.objectContaining({ message: "failed", variant: "error" }));
  });

  test("cancels a parked job in the OS", async () => {
    mocks.startPackageInstall.mockResolvedValue(view({ state: "consent-required", percent: 24, preview: preview("container") }));
    startStoreInstall({ request, entry, messages });
    await vi.waitFor(() => expect(installJobFor(key)?.phase).toBe("needs-consent"), { timeout: 5000 });

    dismissStoreInstall(key);
    await vi.waitFor(() => expect(mocks.cancelPackageInstall).toHaveBeenCalledTimes(1));
    expect(installJobFor(key)).toBeUndefined();
  });
});
