/**
 * Friendly device and browser classification for session user agents.
 * The raw user agent is stored with each session; this turns it into
 * recognizable labels such as "Chrome", "Safari" or "iPhone".
 */

export type SessionDeviceKind =
  | "iphone"
  | "ipad"
  | "android"
  | "mac"
  | "windows"
  | "linux"
  | "chromeos"
  | "other";

export interface SessionDeviceInfo {
  kind: SessionDeviceKind;
  device: string;
  browser: string;
  browserVersion: string | null;
  os: string;
  osVersion: string | null;
}

function versionAfter(value: string, marker: RegExp): string | null {
  const match = marker.exec(value);
  if (!match?.[1]) return null;
  return match[1].replaceAll("_", ".").replace(/\.+$/, "") || null;
}

function browserOf(userAgent: string): { name: string; version: string | null } {
  const candidates: [RegExp, string][] = [
    [/EdgiOS\/([\d.]+)/, "Edge"],
    [/EdgA?\/([\d.]+)/, "Edge"],
    [/OPR\/([\d.]+)/, "Opera"],
    [/SamsungBrowser\/([\d.]+)/, "Samsung Internet"],
    [/FxiOS\/([\d.]+)/, "Firefox"],
    [/Firefox\/([\d.]+)/, "Firefox"],
    [/CriOS\/([\d.]+)/, "Chrome"],
    [/Chrome\/([\d.]+)/, "Chrome"],
    [/Vivaldi\/([\d.]+)/, "Vivaldi"],
    [/YaBrowser\/([\d.]+)/, "Yandex"],
    [/DuckDuckGo\/([\d.]+)/, "DuckDuckGo"],
    [/Version\/([\d.]+).*Safari\//, "Safari"],
    [/Safari\/([\d.]+)/, "Safari"],
  ];
  for (const [pattern, name] of candidates) {
    const match = pattern.exec(userAgent);
    if (match) return { name, version: match[1] ?? null };
  }
  return { name: "", version: null };
}

function deviceOf(userAgent: string): { kind: SessionDeviceKind; device: string; os: string; osVersion: string | null } {
  const iosVersion = versionAfter(userAgent, /(?:CPU (?:iPhone )?OS|iPhone OS) ([\d_]+)/);
  if (/iPad/i.test(userAgent) || (/Macintosh/i.test(userAgent) && /Mobile\//i.test(userAgent) && !/Mac OS X/i.test(userAgent))) {
    return { kind: "ipad", device: "iPad", os: "iPadOS", osVersion: iosVersion };
  }
  if (/iPhone|iPod/i.test(userAgent)) {
    return { kind: "iphone", device: /iPod/i.test(userAgent) ? "iPod touch" : "iPhone", os: "iOS", osVersion: iosVersion };
  }
  if (/Android/i.test(userAgent)) {
    const androidVersion = versionAfter(userAgent, /Android ([\d.]+)/);
    const model = /Android [^;)]*;\s*([^;)]+?)(?:\s+Build\/|\)|;)/i.exec(userAgent)?.[1]?.trim();
    const usefulModel = model && !/^(wv|K|Mobile|Linux; U)$/i.test(model) && model.length <= 48 ? model : "";
    return {
      kind: "android",
      device: usefulModel || "Android",
      os: "Android",
      osVersion: androidVersion,
    };
  }
  if (/CrOS/i.test(userAgent)) {
    return { kind: "chromeos", device: "Chromebook", os: "ChromeOS", osVersion: versionAfter(userAgent, /CrOS [^ ]+ ([\d.]+)/) };
  }
  if (/Windows/i.test(userAgent)) {
    const ntVersion = versionAfter(userAgent, /Windows NT ([\d.]+)/);
    const osVersion = ntVersion === "10.0" ? "10/11" : ntVersion === "6.3" ? "8.1" : ntVersion === "6.2" ? "8" : ntVersion === "6.1" ? "7" : ntVersion;
    return { kind: "windows", device: "Windows PC", os: "Windows", osVersion };
  }
  if (/Macintosh|Mac OS X/i.test(userAgent)) {
    return { kind: "mac", device: "Mac", os: "macOS", osVersion: versionAfter(userAgent, /Mac OS X ([\d_]+)/) };
  }
  if (/Linux/i.test(userAgent)) {
    return { kind: "linux", device: "Linux PC", os: "Linux", osVersion: null };
  }
  return { kind: "other", device: "", os: "", osVersion: null };
}

export function describeSessionDevice(userAgent: string | null | undefined): SessionDeviceInfo {
  const raw = userAgent?.trim() ?? "";
  if (!raw) {
    return { kind: "other", device: "", browser: "", browserVersion: null, os: "", osVersion: null };
  }
  const browser = browserOf(raw);
  const device = deviceOf(raw);
  return {
    kind: device.kind,
    device: device.device,
    browser: browser.name,
    browserVersion: browser.version,
    os: device.os,
    osVersion: device.osVersion,
  };
}
