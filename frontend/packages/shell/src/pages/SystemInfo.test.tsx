import { render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import type { SystemInfoData } from "../system-info";

vi.mock("@rumahl/ui", () => ({ useTheme: () => ({ theme: { name: "Iris" } }) }));
vi.mock("../i18n", () => ({ useI18n: () => ({ t: (key: string) => key, locale: "en" }) }));
vi.mock("../system-labels", () => ({
  buildLabel: () => "test build",
  osName: () => "rumahl OS",
  sharedVersionLabel: () => "test version"
}));
vi.mock("../shell/ShellContext", () => ({
  useShell: () => ({
    snapshot: {
      shellBuildId: "test",
      revision: "rev-1",
      user: { locale: "en" },
      systemStatus: { protection: "active", installedAppCount: 0, observedAtUnixMs: 0 }
    },
    mode: "desktop",
    live: { request: vi.fn(), demo: false }
  })
}));

import { SystemInfo } from "./SystemInfo";

const info: SystemInfoData = {
  systemInfoVersion: 1,
  at: 1_790_000_000,
  hardware: {
    sensors: { sensorsVersion: 1, host: "rumahl-host", uptime: 120, cores: 4, level: "information", at: 1_790_000_000, metrics: [] },
    cpuModel: "Test CPU",
    memoryTotal: 8 * 1024 ** 3,
    memoryUsed: 2 * 1024 ** 3,
    disks: []
  },
  system: {
    network: {
      hostname: "rumahl-host",
      interfaces: [{ name: "eth0", state: "up", mac: "02:00:00:00:00:01", addresses: ["192.168.1.20/24"] }],
      gateway: "192.168.1.1",
      dns: ["1.1.1.1"],
      level: "information"
    },
    storage: { mount: "/", total: 100 * 1024 ** 3, used: 40 * 1024 ** 3, available: 60 * 1024 ** 3, percent: 40, level: "information" },
    os: { version: "2.0.0", osRelease: { PRETTY_NAME: "rumahl OS 2.0" }, build: "build-1", kernel: "6.12.0" }
  }
};

test("the overview shows operating system and status without platform configuration", () => {
  render(<SystemInfo info={info} />);
  expect(screen.getByText("rumahl OS 2.0")).toBeInTheDocument();
  expect(screen.getByText("6.12.0")).toBeInTheDocument();
  expect(screen.getByText("test version")).toBeInTheDocument();
  expect(screen.getByText("settings.system.protection")).toBeInTheDocument();
  expect(screen.queryByText("settings.system.config")).toBeNull();
  expect(screen.queryByText("RUMAHL_PUBLIC_ORIGIN")).toBeNull();
  expect(screen.queryByText("192.168.1.20/24")).toBeNull();
});
