import { beforeEach, expect, test } from "vitest";
import {
  addCustomWallpaper,
  bundledWallpaperSource,
  customWallpaperValue,
  pickWallpaperVariant,
  readCustomWallpaper,
  readCustomWallpapers,
  removeCustomWallpaper,
  resolveWallpaper,
  wallpaperTargetLongEdge,
  wallpaperVariantLongEdges,
} from "./wallpapers";

beforeEach(() => { localStorage.clear(); });

test("saves several custom wallpapers and keeps them selectable", () => {
  const one = { id: "one", name: "Lake", image: "data:image/jpeg;base64,AAAA", tone: "#112233", kind: "image" as const };
  const two = { id: "two", name: "Forest", image: "data:image/jpeg;base64,BBBB", tone: "#224422", kind: "video" as const };
  addCustomWallpaper(one);
  const gallery = addCustomWallpaper(two);
  expect(gallery.map((entry) => entry.name)).toEqual(["Lake", "Forest"]);
  expect(readCustomWallpapers()).toHaveLength(2);
  expect(resolveWallpaper(customWallpaperValue("one"))).toBe('url("data:image/jpeg;base64,AAAA")');
  expect(readCustomWallpaper(customWallpaperValue("two"))).toMatchObject({ tone: "#224422", kind: "video" });
  expect(resolveWallpaper("custom")).toContain("AAAA");
  const left = removeCustomWallpaper("one");
  expect(left.map((entry) => entry.id)).toEqual(["two"]);
  expect(resolveWallpaper(customWallpaperValue("one"))).toContain("wallpaper-ashim-dsilva");
});

test("migrates the legacy single custom wallpaper", () => {
  localStorage.setItem("rumahl.wallpaper.custom.v1", JSON.stringify({
    image: "data:image/jpeg;base64,LEGACY",
    tone: "#334455",
  }));
  expect(readCustomWallpaper("custom")).toMatchObject({ id: "legacy", tone: "#334455" });
  expect(resolveWallpaper("custom")).toBe('url("data:image/jpeg;base64,LEGACY")');
});

test("builds resolution copies without upscaling and picks by viewport", () => {
  expect(wallpaperVariantLongEdges(4000)).toEqual([960, 1280, 1600, 1920, 2560, 3840]);
  expect(wallpaperVariantLongEdges(1500)).toEqual([960, 1280, 1500]);
  expect(wallpaperVariantLongEdges(800)).toEqual([800]);
  expect(pickWallpaperVariant([960, 1280, 1600, 1920, 2560], 1500)).toBe(1600);
  expect(pickWallpaperVariant([960, 1280, 1600, 1920, 2560], 1920)).toBe(1920);
  expect(pickWallpaperVariant([960, 1280], 3840)).toBe(1280);
  expect(pickWallpaperVariant([], 1920)).toBeNull();
});

test("derives the wallpaper pixel target from viewport size and density", () => {
  expect(wallpaperTargetLongEdge(1920, 1080, 1)).toBe(1920);
  expect(wallpaperTargetLongEdge(1440, 900, 2)).toBe(2880);
  expect(wallpaperTargetLongEdge(800, 600, 6)).toBe(2400);
  expect(wallpaperTargetLongEdge(800, 600, 0)).toBe(800);
});

test("maps bundled photo tokens to a separate variant cache key", () => {
  expect(bundledWallpaperSource("photo:towner")).toMatchObject({ token: "photo:towner", mediaKey: "bundled:photo:towner" });
  expect(bundledWallpaperSource("default")?.mediaKey).toBe("bundled:default");
  expect(bundledWallpaperSource("linear-gradient(160deg, #000, #fff)")).toBeNull();
});
