import { OFFICIAL_STORE_INDEX_URL, type StoreAppEntry, type StoreAppRequirement, type StoreDistribution } from "./sources";
import chromeIcon from "./browsers/chrome.svg";
import chromeGemini from "./browsers/chrome-gemini.webp";
import chromeExtensions from "./browsers/chrome-extensions.webp";
import chromeDevices from "./browsers/chrome-devices.webp";
import edgeIcon from "./browsers/edge.svg";
import edgeShot from "./browsers/edge.avif";
import braveIcon from "./browsers/brave.png";
import braveShot from "./browsers/brave-shot.png";
import chromiumIcon from "./browsers/chromium.svg";
import chromiumShot from "./browsers/chromium-shot.png";
import linuxRuntimeIcon from "./browsers/linux-runtime.svg";
import linuxRuntimeShot from "./browsers/linux-runtime-shot.png";
import streamingEngineIcon from "./browsers/streaming-engine.svg";

/**
 * The first-party Linux Runtime browser catalogue. The entries carry the real
 * developer artwork and the signed distribution fields; the signed upstream
 * packages themselves live in the Store index, not in this module. The Store
 * never invents a package or downloads a binary from a store-supplied URL on
 * its own.
 */
export const LINUX_RUNTIME_ALPHA_SOURCE = {
  id: "builtin:linux-runtime-alpha",
  name: "Linux Runtime (Alpha)",
  url: OFFICIAL_STORE_INDEX_URL,
  enabled: true
} as const;

interface AlphaBrowser {
  id: string;
  title: string;
  summary: string;
  description: string;
  developer: string;
  license: string;
  projectUrl: string;
  iconUrl: string;
  screenshots: string[];
  featured?: boolean;
  requires?: StoreAppRequirement[];
  distribution: StoreDistribution;
}

function browserEntry(browser: AlphaBrowser): StoreAppEntry {
  const source = browser.distribution.source ?? browser.distribution.terms ?? browser.projectUrl;
  return {
    sourceId: LINUX_RUNTIME_ALPHA_SOURCE.id,
    sourceName: LINUX_RUNTIME_ALPHA_SOURCE.name,
    id: browser.id,
    title: browser.title,
    version: "Alpha 1",
    summary: browser.summary,
    description: browser.description,
    publisher: browser.developer,
    developer: browser.developer,
    maintainer: "rumahl Community",
    license: browser.license,
    distribution: browser.distribution,
    alpha: true,
    packageUrl: source,
    sourceUrl: browser.projectUrl,
    runtime: "upstream",
    lifecycle: "on-demand",
    signed: false,
    versionHistory: [{ version: "Alpha 1", releaseNotes: "", packageUrl: source, signed: false }],
    categories: ["Web Browser"],
    iconUrl: browser.iconUrl,
    screenshots: browser.screenshots,
    requires: browser.requires ?? [{ appId: "com.rumahl.linux-runtime", role: "runtime" }],
    screenshotAspect: "landscape",
    rating: null,
    downloads: null,
    featured: browser.featured === true,
    permissions: ["com.rumahl.os.network", "com.rumahl.os.network.private", "com.rumahl.os.network.internal", "com.rumahl.os.files", "com.rumahl.os.clipboard", "com.rumahl.os.notification", "com.rumahl.os.background"],
    searchTags: [],
    fullAccess: false
  };
}

export const LINUX_RUNTIME_ALPHA_APPS: readonly StoreAppEntry[] = [
  browserEntry({
    id: "com.google.chrome",
    title: "Google Chrome",
    summary: "Google's browser, streamed through the rumahl Linux Runtime.",
    description: "Google Chrome is proprietary software from Google LLC. The rumahl package downloads the original Chrome package directly from Google at install time and verifies the vendor signature; rumahl does not redistribute the browser. The rumahl Community maintains this Store entry and is not affiliated with Google.",
    developer: "Google LLC",
    license: "Proprietary",
    projectUrl: "https://www.google.com/chrome/",
    iconUrl: chromeIcon,
    screenshots: [chromeGemini, chromeExtensions, chromeDevices],
    featured: true,
    distribution: {
      type: "upstream",
      redistribution: false,
      source: "https://dl.google.com/linux/chrome/deb/",
      package: "google-chrome-stable",
      terms: "https://www.google.com/chrome/terms/"
    }
  }),
  browserEntry({
    id: "com.microsoft.edge",
    title: "Microsoft Edge",
    summary: "Microsoft's Chromium-based browser, streamed through the Linux Runtime.",
    description: "Microsoft Edge is proprietary software from Microsoft Corporation. The rumahl package downloads the original Edge package directly from Microsoft at install time and verifies the vendor signature; rumahl does not redistribute the browser. The rumahl Community maintains this Store entry and is not affiliated with Microsoft.",
    developer: "Microsoft Corporation",
    license: "Proprietary",
    projectUrl: "https://www.microsoft.com/edge",
    iconUrl: edgeIcon,
    screenshots: [edgeShot],
    distribution: {
      type: "upstream",
      redistribution: false,
      source: "https://packages.microsoft.com/repos/edge/",
      package: "microsoft-edge-stable",
      terms: "https://www.microsoft.com/servicesagreement"
    }
  }),
  browserEntry({
    id: "com.brave.browser",
    title: "Brave",
    summary: "Brave's privacy-focused Chromium browser, streamed through the Linux Runtime.",
    description: "Brave is built on Chromium and published by Brave Software. The rumahl package is planned as a bundled Linux Runtime image after the licence review; this alpha entry shows the intended distribution and provenance. The rumahl Community maintains this Store entry and is not affiliated with Brave Software.",
    developer: "Brave Software",
    license: "MPL-2.0 + proprietary components",
    projectUrl: "https://brave.com/",
    iconUrl: braveIcon,
    screenshots: [braveShot],
    featured: true,
    distribution: {
      type: "bundled",
      redistribution: false,
      source: "https://brave.com/download/",
      package: "brave-browser",
      terms: "https://brave.com/terms-of-use/"
    }
  }),
  browserEntry({
    id: "org.chromium.chromium",
    title: "Chromium",
    summary: "The open-source Chromium browser, streamed through the Linux Runtime.",
    description: "Chromium is the open-source browser project behind Chrome and Edge. This alpha entry is planned as a bundled Linux Runtime image; the Store will publish the exact source revision and build provenance before installation is enabled. The rumahl Community maintains this Store entry and is not affiliated with the Chromium project.",
    developer: "The Chromium Project",
    license: "BSD-3-Clause and other open-source licenses",
    projectUrl: "https://www.chromium.org/",
    iconUrl: chromiumIcon,
    screenshots: [chromiumShot],
    distribution: {
      type: "bundled",
      redistribution: true,
      source: "https://www.chromium.org/getting-involved/download-chromium/",
      package: "chromium",
      terms: "https://www.chromium.org/terms/"
    }
  }),
  {
    sourceId: LINUX_RUNTIME_ALPHA_SOURCE.id,
    sourceName: LINUX_RUNTIME_ALPHA_SOURCE.name,
    id: "com.rumahl.linux-runtime",
    title: "rumahl Linux Runtime",
    version: "Alpha 1",
    summary: "The isolated Linux environment that runs streamed desktop apps.",
    description: "The rumahl Linux Runtime prepares a per-installation rootfs, verifies the vendor package and runs desktop software inside an isolated session. Browsers and other streamed apps use this runtime instead of shipping a separate Linux image. The runtime itself uses the rumahl Display Engine to present its windows.",
    publisher: "rumahl",
    developer: "rumahl",
    maintainer: "rumahl",
    license: "rumahl OS component",
    alpha: true,
    packageUrl: "https://github.com/rumahl/apps",
    sourceUrl: "https://github.com/rumahl/apps",
    runtime: "runtime",
    lifecycle: "on-demand",
    signed: false,
    versionHistory: [{ version: "Alpha 1", releaseNotes: "", packageUrl: "https://github.com/rumahl/apps", signed: false }],
    categories: ["System"],
    iconUrl: linuxRuntimeIcon,
    screenshots: [linuxRuntimeShot],
    requires: [{ appId: "com.rumahl.streaming", capability: "com.rumahl.streaming.v1", role: "service" }],
    screenshotAspect: "landscape",
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    searchTags: [],
    fullAccess: false,
    system: "app"
  },
  {
    sourceId: LINUX_RUNTIME_ALPHA_SOURCE.id,
    sourceName: LINUX_RUNTIME_ALPHA_SOURCE.name,
    id: "com.rumahl.streaming",
    title: "rumahl Display Engine",
    version: "Alpha 1",
    summary: "Presents app windows from the rumahl Linux Runtime and forwards input and audio.",
    description: "The rumahl Display Engine is a shared rumahl system service and the Selkies fork used by rumahl OS. It presents windows from the rumahl Linux Runtime to the shell and forwards input, audio and clipboard events. One installation is shared by compatible apps.",
    publisher: "rumahl",
    developer: "rumahl",
    maintainer: "rumahl",
    license: "rumahl OS component",
    alpha: true,
    packageUrl: "https://github.com/rumahl/apps",
    sourceUrl: "https://github.com/rumahl/apps",
    runtime: "native",
    lifecycle: "always-on",
    signed: false,
    versionHistory: [{ version: "Alpha 1", releaseNotes: "", packageUrl: "https://github.com/rumahl/apps", signed: false }],
    categories: ["System"],
    iconUrl: streamingEngineIcon,
    screenshots: [],
    screenshotAspect: "landscape",
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    searchTags: [],
    fullAccess: false,
    system: "service"
  }
];
