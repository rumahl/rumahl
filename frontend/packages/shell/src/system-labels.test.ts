import { describe, expect, test } from "vitest";
import { buildLabel, osName, sharedVersionLabel, versionLabel } from "./system-labels";
import { SHELL_VERSION } from "./version";

describe("system labels", () => {
  test("marks demo sessions without hiding the real identifiers", () => {
    expect(osName(true)).toBe("rumahl OS Demo");
    expect(osName(false)).toBe("rumahl OS");
    expect(buildLabel("shell-abc", true)).toBe("DEMO-shell-abc");
    expect(buildLabel("shell-abc", false)).toBe("shell-abc");
    expect(versionLabel(true)).toBe(`DEMO-${SHELL_VERSION}`);
    expect(versionLabel(false)).toBe(SHELL_VERSION);
  });

  test("uses the backend version for both system and display", () => {
    expect(sharedVersionLabel("2.4.0", false)).toBe("2.4.0");
    expect(sharedVersionLabel("2.4.0", true)).toBe("DEMO-2.4.0");
    expect(sharedVersionLabel("DEMO-2.4.0", true)).toBe("DEMO-2.4.0");
    expect(sharedVersionLabel(null, false)).toBe(SHELL_VERSION);
    expect(sharedVersionLabel("  ", true)).toBe(`DEMO-${SHELL_VERSION}`);
  });
});
