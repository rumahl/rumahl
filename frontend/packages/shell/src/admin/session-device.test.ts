import { describe, expect, test } from "vitest";
import { describeSessionDevice } from "./session-device";

describe("describeSessionDevice", () => {
  test("recognizes iPhone Chrome", () => {
    const info = describeSessionDevice("Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1");
    expect(info).toMatchObject({ kind: "iphone", device: "iPhone", browser: "Chrome", browserVersion: "131.0.6778.73", os: "iOS", osVersion: "18.2" });
  });

  test("recognizes Windows Edge and Android tablet", () => {
    expect(describeSessionDevice("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0")).toMatchObject({
      kind: "windows", device: "Windows PC", browser: "Edge", os: "Windows", osVersion: "10/11",
    });
    expect(describeSessionDevice("Mozilla/5.0 (Linux; Android 15; Pixel 9 Build/AP3A; wv) AppleWebKit/537.36 Chrome/131.0.0.0 Mobile Safari/537.36")).toMatchObject({
      kind: "android", browser: "Chrome", os: "Android", osVersion: "15",
    });
  });

  test("falls back for empty or unknown user agents", () => {
    expect(describeSessionDevice(null)).toMatchObject({ kind: "other", device: "", browser: "" });
    expect(describeSessionDevice("curl/8.0")).toMatchObject({ kind: "other", browser: "" });
    expect(describeSessionDevice("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Version/18.2 Safari/605.1.15")).toMatchObject({
      kind: "mac", device: "Mac", browser: "Safari", os: "macOS", osVersion: "10.15.7",
    });
  });
});
