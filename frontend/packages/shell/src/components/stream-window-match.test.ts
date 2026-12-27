import { describe, expect, test } from "vitest";
import { streamWindowMatches } from "./StreamRenderer";

describe("stream window binding", () => {
  test("matches the session id set at launch", () => {
    const window = { streamId: "session-a", location: "/app/com.example.one" };
    expect(streamWindowMatches(window, "session-a", "/somewhere", "com.example.one")).toBe(true);
    expect(streamWindowMatches({ streamId: "session-a" }, "session-b", null, undefined)).toBe(false);
  });

  test("does not bind a prefix app id to another window", () => {
    const demo = { location: "/app/com.rumahl.streamdemo-default" };
    expect(streamWindowMatches(demo, "session", null, "com.rumahl.streamdemo")).toBe(false);
    expect(streamWindowMatches(demo, "session", null, "com.rumahl.streamdemo-default")).toBe(true);
  });

  test("uses the exact window location and ignores query strings", () => {
    const window = { location: "/app/com.example.one?tab=two" };
    expect(streamWindowMatches(window, "session", "/app/com.example.one?tab=two", "com.example.one")).toBe(true);
    expect(streamWindowMatches(window, "session", "/app/com.example.two", "com.example.one")).toBe(true);
    expect(streamWindowMatches(window, "session", "/app/com.example.other", "com.example.two")).toBe(false);
  });
});
