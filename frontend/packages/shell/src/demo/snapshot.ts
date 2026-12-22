import type { ShellSnapshotV1 } from "@rumahl/contracts";
import { SHELL_BUILD_ID } from "../build-id";

export const demoSnapshot = {
  snapshotVersion: 1,
  uiContractVersion: 1,
  extensionApiVersion: 1,
  shellBuildId: SHELL_BUILD_ID,
  revision: "demo-only-revision-001",
  user: {
    displayName: "Kaim",
    username: "demo",
    locale: "en-US",
    role: "owner"
  },
  theme: {
    id: "com.rumahl.default",
    stylesheetUrl:
      "/shell/themes/sha256-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.css",
    windowChrome: "standard",
    shellLayout: "dock",
    launcherLayout: "springboard",
    tokens: {}
  },
  apps: [],
  workspace: null,
  mode: "desktop",
  systemStatus: {
    protection: "active",
    installedAppCount: 12,
    observedAtUnixMs: 1_790_106_120_000,
    lastActivityAtUnixMs: 1_790_105_880_000
  },
  contributions: [
    {
      kind: "command",
      id: "com.rumahl.apps.install",
      title: "Install app",
      capability: "com.rumahl.apps.install"
    },
    {
      kind: "search_provider",
      id: "com.example.notes.search",
      title: "Search notes",
      capability: "com.example.notes.search"
    },
    {
      kind: "widget",
      id: "com.example.home.dashboard",
      title: "Home",
      slot: "dashboard_widgets",
      entrypoint: "dashboard"
    }
  ]
} as const satisfies ShellSnapshotV1;
