import { describe, expect, test } from "vitest";
import { checkAppUpdates, compareVersions, isNewerVersion } from "./updates";
import { appCategory } from "./taxonomy";
import type { InstalledApp } from "./client";
import type { StoreSource } from "../store/sources";
import type { ShellRequest } from "../snapshot-client";
import type { Theme } from "@rumahl/ui/themes";

const source: StoreSource = {
  id: "https://store.example/index.json",
  name: "Example",
  url: "https://store.example/index.json",
  enabled: true
};

function installed(id: string, version: string): InstalledApp {
  return { id, installationId: `installation-${id}`, title: id, version, launchable: true, runtime: "web" };
}

describe("app update checks", () => {
  test("compares numeric versions", () => {
    expect(compareVersions("1.2.0", "1.10.0")).toBe(-1);
    expect(isNewerVersion("2.0", "1.9.9")).toBe(true);
    expect(isNewerVersion("1.0.0", "1.0.0")).toBe(false);
  });

  test("finds newer store versions for installed apps", async () => {
    const request = (async () => new Response(JSON.stringify({
      storeVersion: 1,
      name: "Example",
      apps: [
        { id: "notes", title: "Notes", version: "1.2.0", packageUrl: "https://store.example/notes-1.2.0.json" },
        { id: "clock", title: "Clock", version: "2.0.0", packageUrl: "https://store.example/clock-2.0.0.json" }
      ]
    }), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    const result = await checkAppUpdates(request, [source], [installed("notes", "1.0.0"), installed("clock", "2.0.0")], new AbortController().signal);
    expect(result.updates.map((update) => [update.app.id, update.version])).toEqual([["notes", "1.2.0"]]);
    expect(result.failedSources).toEqual([]);
  });

  test("groups apps into the rumahl taxonomy", () => {
    expect(appCategory({ runtime: "web", lifecycle: "on-demand" })).toBe("native");
    expect(appCategory({ runtime: "container", lifecycle: "always-on" })).toBe("server");
    expect(appCategory({ runtime: "upstream", lifecycle: "on-demand" })).toBe("linuxRuntime");
    expect(appCategory({ runtime: "native", lifecycle: "on-demand", system: "app" })).toBe("systemApp");
    expect(appCategory({ runtime: "native", lifecycle: "always-on", system: "service" })).toBe("systemService");
  });

  test("finds newer store versions for installed themes", async () => {
    const request = (async () => new Response(JSON.stringify({
      storeVersion: 1,
      name: "Example",
      apps: [],
      themes: [
        { id: "com.example.paper", title: "Paper", version: "1.3.0", packageUrl: "https://store.example/paper-1.3.0.json" },
        { id: "com.example.dark", title: "Dark", version: "1.0.0", packageUrl: "https://store.example/dark-1.0.0.json" }
      ]
    }), { status: 200, headers: { "content-type": "application/json" } })) as unknown as ShellRequest;
    const installedThemes = [
      { id: "com.example.paper", name: "Paper", version: "1.0.0" },
      { id: "com.example.dark", name: "Dark", version: "1.0.0" }
    ] as unknown as Theme[];
    const result = await checkAppUpdates(request, [source], [], new AbortController().signal, installedThemes);
    expect(result.themeUpdates.map((update) => [update.theme.id, update.version])).toEqual([["com.example.paper", "1.3.0"]]);
  });
});
