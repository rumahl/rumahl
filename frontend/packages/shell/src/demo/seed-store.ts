/**
 * Demo-only store seeding.
 *
 * The public demo should show the official rumahl Store catalogue, but it must
 * not install packages. The Store itself still renders installed sample apps
 * and opens their frames; only the source catalogue is seeded here.
 */
const STORAGE_KEY = "rumahl.store.sources.v1";
const OFFICIAL_URL = "https://store.rumahl.com/store.json";
const OFFICIAL_NAME = "rumahl Store";

interface StoredSource {
  id: string;
  name: string;
  url: string;
  enabled: boolean;
}

function readSources(): StoredSource[] {
  try {
    const value = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "[]");
    if (!Array.isArray(value)) return [];
    return value.filter((entry): entry is StoredSource =>
      Boolean(entry) && typeof entry === "object"
      && typeof entry.id === "string" && typeof entry.name === "string"
      && typeof entry.url === "string" && typeof entry.enabled === "boolean");
  } catch {
    return [];
  }
}

export function seedDemoStoreSource(): void {
  if (typeof localStorage === "undefined") return;
  const sources = readSources();
  const officialIndex = sources.findIndex((source) => {
    try {
      const url = new URL(source.url);
      return url.protocol === "https:" && url.hostname === "store.rumahl.com";
    } catch {
      return false;
    }
  });
  const official: StoredSource = {
    id: OFFICIAL_URL,
    name: OFFICIAL_NAME,
    url: OFFICIAL_URL,
    enabled: true,
  };
  const next = [...sources];
  if (officialIndex === -1) {
    next.unshift(official);
  } else {
    // Older demo sessions may have the /api/catalog endpoint, whose media URLs
    // are not same-origin for the Store. /store.json is the source designed for
    // clients and keeps icons and screenshots behind /media.
    next[officialIndex] = {...next[officialIndex]!, ...official, enabled: true};
  }
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next.slice(0, 16)));
    window.dispatchEvent(new Event("rumahl:store-sources"));
  } catch {
    // A private browser can still browse the seeded catalog for this session.
  }
}
