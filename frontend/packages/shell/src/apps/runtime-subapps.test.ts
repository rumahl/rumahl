import { describe, expect, test } from "vitest";
import { readRuntimeSubappLaunch, runtimeSubappPath, subappLaunchTarget } from "./runtime-subapps";

const subapp = "0123456789abcdef0123456789abcdef";

describe("runtime sub-app routes", () => {
  test("builds and reads a sub-app launch route", () => {
    const path = runtimeSubappPath("com.google.chrome", subapp);
    expect(path).toBe(`/app/com.google.chrome?subapp=${subapp}`);
    expect(readRuntimeSubappLaunch(new URLSearchParams(`subapp=${subapp}&launch=42`))).toEqual({ id: subapp, nonce: "42" });
    expect(subappLaunchTarget(`${path}&launch=42`)).toBe(subapp);
  });

  test("does not treat a companion display route as a new launch", () => {
    expect(subappLaunchTarget(`/app/com.google.chrome?subapp=${subapp}&display=2`)).toBeNull();
    expect(subappLaunchTarget("/app/files")).toBeNull();
    expect(subappLaunchTarget(undefined)).toBeNull();
  });
});
