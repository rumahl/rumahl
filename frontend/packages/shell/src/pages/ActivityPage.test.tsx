import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { App } from "../App";
import { DemoBackend } from "../demo/backend";
import { demoSnapshot } from "../demo/snapshot";
import type { ShellRequest } from "../snapshot-client";

test("opens structured system logs and follows a journal cursor from Activities", async () => {
  const backend = new DemoBackend();
  const request: ShellRequest = async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, location.origin);
    if (url.pathname !== "/api/v1/shell/activity/journal") return backend.request(input, init);
    const older = url.searchParams.has("cursor");
    return Response.json({
      journalVersion: 1,
      entries: [{ cursor: older ? "i=1" : "i=2", at: 1766500000000, source: "rumahl-platform.service",
        message: older ? "Older journal message" : "Service restarted\nExit status 0", priority: 6 }],
      nextCursor: older ? null : "i=2",
    });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents }} initialLocation="/activity" />);
  fireEvent.click(await screen.findByRole("button", { name: "System journal" }));
  fireEvent.click(await screen.findByRole("button", { name: "Service restarted" }));
  expect(screen.getByText(/Exit status 0/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Older entries" }));
  expect(await screen.findByRole("button", { name: "Older journal message" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Service restarted" })).not.toBeInTheDocument();
});

test("opens deeper diagnosis with reported exit information and nearby journal entries", async () => {
  const backend = new DemoBackend();
  const request: ShellRequest = async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, location.origin);
    if (url.pathname !== "/api/v1/shell/activity/journal") return backend.request(input, init);
    const entry = { at: 1766500000000, source: "docker.service", priority: 3,
      cursor: "i=2", message: "Container stopped", diagnostics: { EXIT_STATUS: "1", _SYSTEMD_INVOCATION_ID: "run1" } };
    return Response.json({ journalVersion: 1, nextCursor: null, entries: url.searchParams.has("around")
      ? [entry, { ...entry, at: entry.at - 1500, cursor: "i=1", message: "Health check failed" }]
      : [entry] });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents }} initialLocation="/activity" />);
  fireEvent.click(await screen.findByRole("button", { name: "System journal" }));
  fireEvent.click(await screen.findByRole("button", { name: "Container stopped" }));
  fireEvent.click(screen.getByRole("button", { name: "Analyze event" }));
  expect(screen.getByRole("dialog", { name: "Event diagnosis" })).toBeInTheDocument();
  expect(screen.getByText(/does not identify a definite cause.*Exit status: 1/)).toBeInTheDocument();
  expect(await screen.findByText("Health check failed")).toBeInTheDocument();
  expect(screen.getByText("No trigger was recorded.")).toBeInTheDocument();
});

test("keeps the host and archive channels out of regular user Activity", async () => {
  const backend = new DemoBackend();
  const snapshot = { ...demoSnapshot, user: { ...demoSnapshot.user, role: "user" as const } };
  render(<App snapshot={snapshot} live={{ request: backend.request, openEvents: backend.openEvents }} initialLocation="/activity" />);
  expect(await screen.findByRole("button", { name: "App logs" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "System journal" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Container archive" })).not.toBeInTheDocument();
});

test("shows installation-scoped stdout and stderr together in Activity", async () => {
  const backend = new DemoBackend();
  const id = "com.rumahl.demo.notes";
  const installationId = "01990000-0000-7000-8000-000000000101";
  const request: ShellRequest = async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, location.origin);
    if (url.pathname === "/api/v1/shell/apps") return Response.json({
      catalogVersion: 1, apps: [{ id, installationId, title: "Notes", version: "1.0.0", launchable: true, runtime: "container" }],
    });
    if (url.pathname === `/api/v1/shell/apps/${id}/logs`) {
      expect(url.searchParams.get("installationId")).toBe(installationId);
      return Response.json({ logsVersion: 1, id, installationId, truncated: true, lines: [
        { service: "main", stream: "stdout", timestamp: "2026-12-24T11:00:00Z", message: "App listening" },
        { service: "database", stream: "stderr", timestamp: "2026-12-24T11:01:00Z", message: "Database unavailable" },
      ] });
    }
    return backend.request(input, init);
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents }} initialLocation="/activity" />);
  fireEvent.click(await screen.findByRole("button", { name: "App logs" }));
  expect(await screen.findByRole("button", { name: "Database unavailable" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "App listening" })).toBeInTheDocument();
  expect(screen.getByText("Standard error")).toBeInTheDocument();
  expect(screen.getByText("Some output is missing or was shortened.")).toBeInTheDocument();
});

test("uses the recorded audit actor and fetches related events outside the visible filter", async () => {
  const backend = new DemoBackend();
  const request: ShellRequest = async (input, init) => {
    const url = new URL(input instanceof Request ? input.url : input, location.origin);
    if (url.pathname !== "/api/v1/recovery/audit") return backend.request(input, init);
    const actor = "service:runtime";
    const event = { sequence: 2, at: 1766500000, actor, action: "app-launch-failed", outcome: "failure", target: "com.example.notes" };
    return Response.json({ nextOffset: null, events: url.searchParams.has("since")
      ? [event, { ...event, sequence: 1, at: event.at - 1, action: "service-started", outcome: "success" }]
      : [event] });
  };
  render(<App snapshot={demoSnapshot} live={{ request, openEvents: backend.openEvents }} initialLocation="/activity" />);
  fireEvent.click(await screen.findByRole("button", { name: /app could not start/i }));
  fireEvent.click(screen.getByRole("button", { name: "Analyze event" }));
  const diagnosis = within(screen.getByRole("dialog", { name: "Event diagnosis" }));
  expect(diagnosis.getByText("service:runtime")).toBeInTheDocument();
  expect(diagnosis.getByText("No trigger was recorded.")).toBeInTheDocument();
  expect(await screen.findByText(/service started/i)).toBeInTheDocument();
});
