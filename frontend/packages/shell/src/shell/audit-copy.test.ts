import { describe, expect, test } from "vitest";
import { english } from "@rumahl/ui/i18n/locales/en";
import type { AuditEvent } from "../apps/recovery-client";
import { describeAuditEvent } from "./audit-copy";

const t = (key: keyof typeof english, parameters?: Readonly<Record<string, string | number>>): string => {
  const message = english[key];
  let text: string = typeof message === "string" ? message : message.other;
  for (const [name, value] of Object.entries(parameters ?? {})) {
    text = text.replaceAll(`{${name}}`, String(value));
  }
  return text;
};

function event(value: Partial<AuditEvent>): AuditEvent {
  return { sequence: 1, at: 1_700_000_000, actor: "os", action: "activity", outcome: "success", target: null, ...value };
}

describe("describeAuditEvent", () => {
  test("names the app and explains a launch failure", () => {
    const copy = describeAuditEvent(t, event({
      actor: "app:com.google.chrome", action: "app-launch-failed", outcome: "failure", target: "com.google.chrome"
    }), [{ id: "com.google.chrome", title: "Google Chrome" }]);
    expect(copy.title).toBe("App could not start");
    expect(copy.source).toBe("Google Chrome");
    expect(copy.target).toBe("Google Chrome");
    expect(copy.description).toContain("Google Chrome could not start");
    expect(copy.description).toContain("Activity Manager");
    expect(copy.technical.action).toBe("app-launch-failed");
  });

  test("explains background errors without exposing the raw code in the main copy", () => {
    const copy = describeAuditEvent(t, event({
      actor: "app:com.google.chrome", action: "app-background-error", outcome: "failure", target: "script-error"
    }), [{ id: "com.google.chrome", title: "Google Chrome" }]);
    expect(copy.description).toContain("Google Chrome reported a problem");
    expect(copy.description).toContain("A script stopped working");
  });

  test("explains denied permissions and suggests where to change them", () => {
    const copy = describeAuditEvent(t, event({
      actor: "app:example.notes", action: "capability-denied", outcome: "denied", target: "os.net.request"
    }), [{ id: "example.notes", title: "Notes" }]);
    expect(copy.title).toBe("Permission denied");
    expect(copy.description).toContain("Notes tried to do something");
    expect(copy.advice).toContain("Settings");
    expect(copy.target).toBe("network access");
  });

  test("turns navigation activity into a readable target", () => {
    const copy = describeAuditEvent(t, event({
      actor: "user:abc", action: "activity", outcome: "success", target: "navigate /app/com.google.chrome"
    }), [{ id: "com.google.chrome", title: "Google Chrome" }]);
    expect(copy.description).toBe("Opened Google Chrome");
    expect(copy.target).toBe("Google Chrome");
  });

  test("resolves sub-app targets to the sub-app name", () => {
    const copy = describeAuditEvent(t, event({
      actor: "app:com.google.chrome", action: "app-launched", outcome: "success", target: "subapp:abc123"
    }), [
      { id: "com.google.chrome", title: "Google Chrome" },
      { id: "com.google.chrome.subapp.abc123", title: "Visual Studio Code", subapp: { parent: "com.google.chrome", id: "abc123" } }
    ]);
    expect(copy.target).toBe("Visual Studio Code");
  });
});
