import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";

const state = vi.hoisted(() => ({
  entries: [{ name: "TS_ACCEPT_DNS", value: "true" }] as { name: string; value: string }[],
  saved: null as null | { name: string; value: string }[],
  restarted: false,
  live: { request: () => {} },
}));

vi.mock("../shell/ShellContext", () => ({ useShell: () => ({ live: state.live }) }));
vi.mock("../i18n", () => ({ useI18n: () => ({ t: (key: string, values?: Record<string, unknown>) =>
  values ? `${key}:${JSON.stringify(values)}` : key }) }));
vi.mock("./client", () => ({
  fetchAppEnvironment: vi.fn(async () => ({ entries: state.entries, restarted: false })),
  updateAppEnvironment: vi.fn(async (_request: unknown, _app: unknown, entries: { name: string; value: string }[]) => {
    state.saved = entries;
    state.entries = entries;
    return { entries, restarted: state.restarted };
  }),
  formatAppActionError: vi.fn(() => "error"),
}));

import { AppEnvironmentEditor } from "./AppEnvironmentEditor";

const app = {
  id: "com.tailscale.server",
  installationId: "01990000-0000-7000-8000-000000000001",
  title: "Tailscale",
  version: "1.106.6",
  launchable: false,
  runtime: "container" as const,
  lifecycle: "always-on" as const,
};

beforeEach(() => {
  state.entries = [{ name: "TS_ACCEPT_DNS", value: "true" }];
  state.saved = null;
  state.restarted = false;
});

test("edits and saves container environment variables", async () => {
  render(<AppEnvironmentEditor app={app} />);
  expect(await screen.findByDisplayValue("TS_ACCEPT_DNS")).toBeInTheDocument();
  const value = screen.getByDisplayValue("true");
  fireEvent.change(value, { target: { value: "false" } });
  fireEvent.click(screen.getByRole("button", { name: "appEnvironment.add" }));
  const names = screen.getAllByLabelText("appEnvironment.name");
  fireEvent.change(names[1]!, { target: { value: "TS_AUTHKEY" } });
  const values = screen.getAllByLabelText("appEnvironment.value");
  fireEvent.change(values[1]!, { target: { value: "tskey-auth-example" } });
  fireEvent.click(screen.getByRole("button", { name: "appEnvironment.save" }));
  await waitFor(() => expect(state.saved).toEqual([
    { name: "TS_ACCEPT_DNS", value: "false" },
    { name: "TS_AUTHKEY", value: "tskey-auth-example" },
  ]));
  expect(await screen.findByText("appEnvironment.saved")).toBeInTheDocument();
});

test("rejects invalid names before saving", async () => {
  render(<AppEnvironmentEditor app={app} />);
  await screen.findByDisplayValue("TS_ACCEPT_DNS");
  fireEvent.click(screen.getByRole("button", { name: "appEnvironment.add" }));
  const names = screen.getAllByLabelText("appEnvironment.name");
  fireEvent.change(names[1]!, { target: { value: "not-valid" } });
  fireEvent.click(screen.getByRole("button", { name: "appEnvironment.save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("appEnvironment.invalidName");
  expect(state.saved).toBeNull();
});
