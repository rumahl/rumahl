import { expect, test } from "vitest";
import { parseNetworkState, validateDraft } from "./network-client";

test("a fixed address is checked before it reaches the device", () => {
  expect(validateDraft({ interface: "eth0", mode: "dhcp" })).toBeNull();
  expect(validateDraft({
    interface: "eth0", mode: "static", address: "192.168.1.50/24", gateway: "192.168.1.1", dns: ["1.1.1.1"]
  })).toBeNull();
  expect(validateDraft({ interface: "eth0", mode: "static", address: "192.168.1.50" })).toBe("invalid-address");
  expect(validateDraft({ interface: "eth0", mode: "static", address: "127.0.0.1/24" })).toBe("invalid-address");
  expect(validateDraft({ interface: "eth0", mode: "static", address: "169.254.1.1/16" })).toBe("invalid-address");
  expect(validateDraft({ interface: "eth0", mode: "static", address: "192.168.1.50/24", gateway: "10.0.0.1" }))
    .toBe("gateway-outside-subnet");
  expect(validateDraft({ interface: "eth0", mode: "static", address: "192.168.1.50/24", gateway: "not-an-ip" }))
    .toBe("invalid-gateway");
  expect(validateDraft({ interface: "eth0", mode: "static", address: "192.168.1.50/24", dns: ["not-an-ip!"] }))
    .toBe("invalid-dns");
});

test("the network state payload is parsed defensively", () => {
  const state = parseNetworkState({
    networkVersion: 1,
    available: true,
    config: { interface: "eth0", mode: "static", address: "192.168.1.50/24", gateway: null, dns: ["1.1.1.1"] },
    interfaces: ["eth0", 7],
    observed: { addresses: ["192.168.1.50"], gateway: "192.168.1.1", dns: ["1.1.1.1"], mode: "automatic" },
    administrator: true,
    applying: false
  });
  expect(state.available).toBe(true);
  expect(state.config?.mode).toBe("static");
  expect(state.interfaces).toEqual(["eth0"]);
  expect(state.observed.mode).toBe("automatic");
  expect(state.administrator).toBe(true);

  const unavailable = parseNetworkState({ available: false, observed: { mode: "weird" } });
  expect(unavailable.config).toBeNull();
  expect(unavailable.observed.mode).toBe("none");
  expect(unavailable.administrator).toBe(false);
});
