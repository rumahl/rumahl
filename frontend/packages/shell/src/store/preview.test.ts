import { expect, test } from "vitest";
import type { StoreAppEntry } from "./sources";
import { MAX_PREVIEW_RESULTS, previewMatches } from "./preview";

function entry(id: string, title: string, extra: Partial<StoreAppEntry> = {}): StoreAppEntry {
  return {
    sourceId: "https://store.rumahl.com/api/catalog",
    sourceName: "rumahl Store",
    id,
    title,
    version: "1.0.0",
    summary: `${title} summary`,
    publisher: "rumahl",
    packageUrl: `https://store.rumahl.com/${id}.json`,
    versionHistory: [],
    categories: [],
    iconUrl: null,
    screenshots: [],
    rating: null,
    downloads: null,
    featured: false,
    permissions: [],
    searchTags: [],
    fullAccess: false,
    ...extra,
  };
}

test("returns no preview for an empty query", () => {
  expect(previewMatches([entry("com.example.notes", "Notes")], "  ", new Set())).toEqual([]);
});

test("matches titles, ids, publishers and categories", () => {
  const entries = [
    entry("com.example.notes", "Notes", { categories: ["Productivity"] }),
    entry("com.example.player", "Player", { publisher: "Acme" }),
  ];
  expect(previewMatches(entries, "notes", new Set()).map((item) => item.id)).toEqual(["com.example.notes"]);
  expect(previewMatches(entries, "acme", new Set()).map((item) => item.id)).toEqual(["com.example.player"]);
  expect(previewMatches(entries, "productivity", new Set()).map((item) => item.id)).toEqual(["com.example.notes"]);
});

test("ranks title prefixes, system entries and installed apps first", () => {
  const entries = [
    entry("com.example.notes", "Notes", { system: "app" }),
    entry("com.example.notepad", "Notepad"),
    entry("com.example.notebook", "Notebook", { system: "service" }),
  ];
  expect(previewMatches(entries, "note", new Set()).map((item) => item.title)).toEqual(["Notebook", "Notes", "Notepad"]);
  expect(previewMatches(entries, "note", new Set(["com.example.notes"])).map((item) => item.title)).toEqual(["Notes", "Notebook", "Notepad"]);
});

test("limits the preview and does not mutate the source list", () => {
  const entries = Array.from({ length: 10 }, (_, index) => entry(`com.example.app${index}`, `App ${index}`));
  const snapshot = entries.map((item) => item.id);
  expect(previewMatches(entries, "app", new Set())).toHaveLength(MAX_PREVIEW_RESULTS);
  expect(entries.map((item) => item.id)).toEqual(snapshot);
});
