import { transferRemaining } from "../components/InstallProgress";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";
import { DemoBackend } from "../demo/backend";

test("updates settings lists OS, all apps together and themes", async () => {
  const backend = new DemoBackend();
  render(<App snapshot={demoSnapshot} live={{ request: backend.request, openEvents: backend.openEvents, demo: { frameOrigin: location.origin } }} initialLocation="/settings/updates" />);
  expect(await screen.findByRole("heading", { name: "Updates" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "rumahl OS" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Apps" })).toBeInTheDocument();
  expect(await screen.findByText("No installed apps.")).toBeInTheDocument();
  expect(document.querySelectorAll(".updates-app-row")).toHaveLength(0);
  expect(screen.queryByRole("heading", { name: "Native apps" })).toBeNull();
  expect(screen.getByRole("heading", { name: "Themes" })).toBeInTheDocument();
  expect(screen.queryByText(/Plugins/i)).toBeNull();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeEnabled();
});

test("account sessions live under Account and mark the current device", async () => {
  const now = Math.floor(Date.now() / 1000);
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ sessions: [{
    sessionId: "00000000-0000-4000-8000-000000000001", userId: "owner", username: "developer", displayName: "Developer",
    authenticatedAt: now - 600, lastSeenAt: now, expiresAt: now + 3600, revokedAt: null, active: true, current: true
  }] }), { status: 200, headers: { "content-type": "application/json" } })));
  try {
    render(<App snapshot={demoSnapshot} initialLocation="/settings/account/sessions" />);
    expect(await screen.findByRole("heading", { name: "Sessions" })).toBeInTheDocument();
    expect(await screen.findByText("This device")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revoke" })).toBeDisabled();
  } finally {
    vi.unstubAllGlobals();
  }
});

test("follows a background download and displays installation without a fabricated percentage", async () => {
  const backend = new DemoBackend();
  const release = { version: "2.0.0", url: "https://example.test/image", kind: "major", notes: "Release details", size: 1000 };
  let reads = 0;
  const request: typeof backend.request = async (input, init) => {
    if (new URL(input instanceof Request ? input.url : input, location.origin).pathname !== "/api/v1/shell/system-updates") {
      return backend.request(input, init);
    }
    reads += 1;
    const complete = reads >= 4;
    return Response.json({
      systemUpdateVersion: 1, channel: "stable", installedVersion: "1.0.0", sequential: false,
      update: release, updates: [release], installing: complete,
      download: { version: release.version, bytes: reads >= 3 ? 1000 : reads === 1 ? 250 : 720, total: 1000, ready: complete, finalizing: reads === 3 },
      system: { ok: true },
    });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents, demo: { frameOrigin: location.origin } }} initialLocation="/settings/updates" />);
  const download = await screen.findByRole("progressbar", { name: "Downloading the system update…" });
  expect(download).toHaveAttribute("aria-valuenow", "25");
  expect(screen.getByRole("button", { name: "Download" })).toBeDisabled();
  await waitFor(() => expect(download).toHaveAttribute("aria-valuenow", "72"), { timeout: 2500 });
  const finishing = await screen.findByRole("progressbar", { name: "Finishing the download" }, { timeout: 2500 });
  expect(finishing).toHaveAttribute("aria-valuenow", "100");
  const install = await screen.findByRole("progressbar", { name: "Installing the update…" }, { timeout: 2500 });
  expect(install).not.toHaveAttribute("aria-valuenow");
  expect(screen.getByRole("button", { name: "Install" })).toBeDisabled();
});

test("filters update categories and keeps release preferences on a separate route", async () => {
  const backend = new DemoBackend();
  const saved = vi.fn();
  const request: typeof backend.request = async (input, init) => {
    if (new URL(input instanceof Request ? input.url : input, location.origin).pathname !== "/api/v1/shell/system-updates") {
      return backend.request(input, init);
    }
    if (init?.method === "PUT") saved(JSON.parse(String(init.body)));
    return Response.json({
      systemUpdateVersion: 1, channel: saved.mock.lastCall?.[0]?.channel ?? "stable",
      autoDownload: true, sequential: false, system: { ok: true },
    });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents, demo: { frameOrigin: location.origin } }} initialLocation="/settings/updates" />);
  expect(await screen.findByRole("heading", { name: "Updates" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Release channel" })).not.toBeInTheDocument();
  const filter = screen.getByRole("group", { name: "Show updates for" });
  fireEvent.click(within(filter).getByRole("button", { name: "Themes" }));
  expect(screen.getByRole("heading", { name: "Themes" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Apps" })).not.toBeInTheDocument();
  fireEvent.click(within(filter).getByRole("button", { name: "rumahl OS" }));
  fireEvent.click(within(document.querySelector(".updates-settings")!).getByRole("link", { name: "Software releases" }));
  const channel = await screen.findByRole("button", { name: "Release channel" });
  fireEvent.click(channel);
  fireEvent.click(await screen.findByRole("option", { name: "Beta" }));
  expect(saved).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(saved).toHaveBeenCalledExactlyOnceWith({ channel: "beta", autoDownload: true, sequential: false }));
});

test("estimates remaining transfer time from observed throughput and drops stale estimates", () => {
  const samples = [{ bytes: 100, at: 1000 }, { bytes: 300, at: 3000 }];
  expect(transferRemaining(samples, 500, 3000)).toBe(2);
  expect(transferRemaining(samples, 300, 3000)).toBeUndefined();
  expect(transferRemaining(samples, 500, 9000)).toBeUndefined();
});

test("allows deleting a downloaded system update and downloading it again", async () => {
  const backend = new DemoBackend();
  const release = { version: "1.0.2", url: "https://example.test/image", kind: "patch", notes: "Release details", size: 1000 };
  let downloaded = true;
  const paths: string[] = [];
  const request: typeof backend.request = async (input, init) => {
    const path = new URL(input instanceof Request ? input.url : input, location.origin).pathname;
    paths.push(`${init?.method ?? "GET"} ${path}`);
    if (path === "/api/v1/shell/system-updates/discard") downloaded = false;
    if (path !== "/api/v1/shell/system-updates") return backend.request(input, init);
    return Response.json({
      systemUpdateVersion: 1, channel: "stable", installedVersion: "1.0.1", sequential: false,
      update: release, updates: [release],
      download: downloaded ? { version: release.version, bytes: 1000, total: 1000, ready: true, finalizing: false } : null,
      system: { ok: true },
    });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents, demo: { frameOrigin: location.origin } }} initialLocation="/settings/updates" />);
  const remove = await screen.findByRole("button", { name: "Delete download" });
  expect(screen.getByRole("button", { name: "Install" })).toBeInTheDocument();
  fireEvent.click(remove);
  await waitFor(() => expect(screen.getByRole("button", { name: "Download" })).toBeEnabled());
  expect(paths).toContain("POST /api/v1/shell/system-updates/discard");
  expect(screen.queryByRole("button", { name: "Delete download" })).not.toBeInTheDocument();
});

test("shows measured system writes and a system-reported installation phase", async () => {
  const backend = new DemoBackend();
  const request: typeof backend.request = async (input, init) => {
    if (new URL(input instanceof Request ? input.url : input, location.origin).pathname !== "/api/v1/shell/system-updates") {
      return backend.request(input, init);
    }
    return Response.json({
      systemUpdateVersion: 1, installing: true,
      system: { ok: true, installProgress: { phase: "writing", written: 600, total: 2400 } },
    });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents, demo: { frameOrigin: location.origin } }} initialLocation="/settings/updates" />);
  const writing = await screen.findByRole("progressbar", { name: "Writing the system update" });
  expect(writing).toHaveAttribute("aria-valuenow", "25");
  expect(screen.getByText("Step 3 of 4")).toBeInTheDocument();
});
