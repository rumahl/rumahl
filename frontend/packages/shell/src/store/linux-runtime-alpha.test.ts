import { describe, expect, test } from "vitest";
import { LINUX_RUNTIME_ALPHA_APPS, LINUX_RUNTIME_ALPHA_SOURCE } from "./linux-runtime-alpha";
import { storeSourceKind } from "./sources";

describe("Linux Runtime alpha catalog", () => {
  test("is a first-party source with the browser previews and shared runtime entries", () => {
    expect(storeSourceKind(LINUX_RUNTIME_ALPHA_SOURCE)).toBe("official");
    expect(LINUX_RUNTIME_ALPHA_APPS.map((entry) => entry.id)).toEqual([
      "com.google.chrome",
      "com.microsoft.edge",
      "com.brave.browser",
      "org.chromium.chromium",
      "com.rumahl.linux-runtime",
      "com.rumahl.streaming"
    ]);
    for (const entry of LINUX_RUNTIME_ALPHA_APPS) {
      expect(entry.alpha).toBe(true);
      expect(entry.sourceId).toBe(LINUX_RUNTIME_ALPHA_SOURCE.id);
      expect(entry.maintainer).toBeTruthy();
      expect(entry.license).toBeTruthy();
      expect(() => new URL(entry.packageUrl)).not.toThrow();
    }
  });

  test("keeps proprietary browsers on the vendor upstream path", () => {
    const chrome = LINUX_RUNTIME_ALPHA_APPS.find((entry) => entry.id === "com.google.chrome");
    const edge = LINUX_RUNTIME_ALPHA_APPS.find((entry) => entry.id === "com.microsoft.edge");
    expect(chrome?.distribution).toMatchObject({ type: "upstream", redistribution: false, package: "google-chrome-stable" });
    expect(edge?.distribution).toMatchObject({ type: "upstream", redistribution: false, package: "microsoft-edge-stable" });
  });

  test("keeps the open-source browsers on the bundled path", () => {
    const brave = LINUX_RUNTIME_ALPHA_APPS.find((entry) => entry.id === "com.brave.browser");
    const chromium = LINUX_RUNTIME_ALPHA_APPS.find((entry) => entry.id === "org.chromium.chromium");
    expect(brave?.distribution).toMatchObject({ type: "bundled" });
    expect(chromium?.distribution).toMatchObject({ type: "bundled", redistribution: true });
  });

  test("browsers require the Linux Runtime and the runtime requires the streaming service", () => {
    for (const entry of LINUX_RUNTIME_ALPHA_APPS.filter((app) => app.distribution)) {
      expect(entry.requires).toEqual([{ appId: "com.rumahl.linux-runtime", role: "runtime" }]);
    }
    const runtime = LINUX_RUNTIME_ALPHA_APPS.find((entry) => entry.id === "com.rumahl.linux-runtime");
    expect(runtime?.requires).toEqual([{
      appId: "com.rumahl.streaming",
      capability: "com.rumahl.streaming.v1",
      role: "service"
    }]);
  });
});
