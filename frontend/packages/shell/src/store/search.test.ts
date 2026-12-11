import { describe, expect, test } from "vitest";
import type { StoreAppEntry } from "./sources";
import { searchStoreApps } from "./search";

function app(id: string, title: string, searchTags: string[], summary = ""): StoreAppEntry {
  return {
    sourceId: "https://store.example/index.json",
    sourceName: "Example",
    id,
    title,
    version: "1.0.0",
    summary,
    publisher: "Example",
    packageUrl: `https://store.example/${id}.json`,
    signed: true,
    versionHistory: [],
    releaseLines: [],
    categories: [],
    searchTags,
    iconUrl: null,
    screenshots: [],
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    fullAccess: false,
  };
}

const home = app("io.home-assistant.app", "Home Assistant", ["Smart Home", "Light Control", "Local Smart Home", "Matter"], "Local home automation");
const immich = app("app.immich.server", "Immich", ["Photos", "Backup", "Gallery"], "Photo and video backup");
const webui = app("com.openwebui.app", "Open WebUI", ["Local AI", "Chat", "LLM"], "Chat with local models");

describe("store search", () => {
  test("matches concatenated words and a missing space", () => {
    expect(searchStoreApps([home, immich, webui], "homeassistant")[0]?.title).toBe("Home Assistant");
    expect(searchStoreApps([home, immich, webui], "smarthome")[0]?.title).toBe("Home Assistant");
  });

  test("matches missing letters and typos", () => {
    expect(searchStoreApps([home, immich, webui], "hass")[0]?.title).toBe("Home Assistant");
    expect(searchStoreApps([home, immich, webui], "assistent")[0]?.title).toBe("Home Assistant");
  });

  test("uses search tags", () => {
    expect(searchStoreApps([home, immich, webui], "light control")[0]?.title).toBe("Home Assistant");
    expect(searchStoreApps([home, immich, webui], "photo backup")[0]?.title).toBe("Immich");
  });

  test("does not return unrelated apps for a specific query", () => {
    const results = searchStoreApps([home, immich, webui], "homeassistant");
    expect(results.map((entry) => entry.title)).toEqual(["Home Assistant"]);
  });
});
