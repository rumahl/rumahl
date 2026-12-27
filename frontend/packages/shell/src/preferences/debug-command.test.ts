import { afterEach, describe, expect, test } from "vitest";
import { readDebugCommand, writeDebugCommand } from "./debug-command";

describe("streaming debug command setting", () => {
  afterEach(() => {
    localStorage.clear();
  });

  test("is off by default and persists the developer switch", () => {
    expect(readDebugCommand()).toBe(false);
    writeDebugCommand(true);
    expect(readDebugCommand()).toBe(true);
    expect(localStorage.getItem("rumahl.streaming.debug-command")).toBe("true");
    writeDebugCommand(false);
    expect(readDebugCommand()).toBe(false);
  });

  test("treats anything but the exact stored true as off", () => {
    localStorage.setItem("rumahl.streaming.debug-command", "yes");
    expect(readDebugCommand()).toBe(false);
  });
});
