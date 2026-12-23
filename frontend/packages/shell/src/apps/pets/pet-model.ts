/**
 * Pet data model.
 *
 * A pet is one small 3D companion: a soft shape, a face, a finish and an
 * accessory. Colours are palette ids and every other value comes from a fixed
 * list, so stored data can never inject styles or markup.
 */
export const PET_SHAPES = ["dot", "heart", "cloud", "flower", "frog", "dog", "cat", "triangle", "capsule", "butterfly", "scalloped", "diamond"] as const;
export type PetShape = (typeof PET_SHAPES)[number];

export const PET_FACES = ["open", "happy", "sleepy", "wink", "surprised", "love", "silly", "grumpy"] as const;
export type PetFace = (typeof PET_FACES)[number];

export const PET_ACCESSORIES = ["none", "glasses", "headphones", "bow", "beret", "flower", "halo", "leaf", "scarf", "star"] as const;
export type PetAccessory = (typeof PET_ACCESSORIES)[number];

export const PET_FINISHES = ["fur", "velvet", "glossy"] as const;
export type PetFinish = (typeof PET_FINISHES)[number];

export const PET_FUR_DENSITIES = ["soft", "plush", "shaggy"] as const;
export type PetFurDensity = (typeof PET_FUR_DENSITIES)[number];

export const PET_GLOWS = ["none", "soft", "strong"] as const;
export type PetGlow = (typeof PET_GLOWS)[number];

export const PET_PLACEMENTS = ["desktop", "launcher", "both"] as const;
export type PetPlacement = (typeof PET_PLACEMENTS)[number];

export const PET_SIZES = ["sm", "md", "lg"] as const;
export type PetSize = (typeof PET_SIZES)[number];

export const PET_BODY_COLORS = [
  "magenta",
  "lemon",
  "lime",
  "azure",
  "rose",
  "mint",
  "sky",
  "lilac",
  "amber",
  "coral",
  "snow",
  "sand",
  "cream",
  "cocoa",
  "sage"
] as const;
export type PetBodyColor = (typeof PET_BODY_COLORS)[number];

export const PET_ACCENT_COLORS = [
  "ink",
  "rose",
  "mint",
  "sky",
  "lilac",
  "amber",
  "coral",
  "slate",
  "white"
] as const;
export type PetAccentColor = (typeof PET_ACCENT_COLORS)[number];

export const PET_RENDERERS = ["3d", "2d"] as const;
export type PetRenderer = (typeof PET_RENDERERS)[number];

export interface PetConfig {
  version: 2;
  name: string;
  shape: PetShape;
  bodyColor: PetBodyColor;
  accentColor: PetAccentColor;
  face: PetFace;
  accessory: PetAccessory;
  finish: PetFinish;
  furDensity: PetFurDensity;
  glow: PetGlow;
  vivid: boolean;
  size: PetSize;
  placement: PetPlacement;
  renderer: PetRenderer;
  quiet: boolean;
}

export const DEFAULT_PET: PetConfig = {
  version: 2,
  name: "Momo",
  shape: "cloud",
  bodyColor: "snow",
  accentColor: "ink",
  face: "open",
  accessory: "bow",
  finish: "fur",
  furDensity: "plush",
  glow: "soft",
  vivid: false,
  size: "md",
  placement: "both",
  renderer: "3d",
  quiet: false
};

const MAX_NAME = 24;

function oneOf<T extends readonly string[]>(values: T, value: unknown): T[number] | null {
  return typeof value === "string" && (values as readonly string[]).includes(value) ? (value as T[number]) : null;
}

function record(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null;
}

export function sanitizePetName(value: unknown): string {
  if (typeof value !== "string") return "";
  return Array.from(value)
    .filter((character) => {
      const code = character.codePointAt(0) ?? 0;
      return code >= 32 && code !== 127;
    })
    .join("")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, MAX_NAME);
}

/** Maps the previous multi-pet model onto the new single companion. */
function migrateLegacy(value: Record<string, unknown>): Record<string, unknown> {
  const body = typeof value.body === "string" ? value.body : "";
  const eyes = typeof value.eyes === "string" ? value.eyes : "";
  const material = typeof value.material === "string" ? value.material : "";
  return {
    version: 2,
    name: value.name,
    shape: body === "blob" ? "cloud" : "dot",
    bodyColor: value.bodyColor,
    accentColor: value.accentColor,
    face: eyes === "happy" || eyes === "sparkle" ? "happy" : eyes === "sleepy" ? "sleepy" : "open",
    accessory: value.accessory,
    finish: material === "solid" ? "velvet" : material === "glass" ? "glossy" : "fur",
    furDensity: "plush",
    glow: "soft",
    vivid: false,
    size: value.size,
    placement: value.placement,
    renderer: "3d",
    quiet: value.quiet
  };
}

export function parsePet(value: unknown): PetConfig | null {
  const raw = record(value);
  if (!raw) return null;
  const candidate = raw.version === 2 ? raw : migrateLegacy(raw);
  const name = sanitizePetName(candidate.name);
  const shape = oneOf(PET_SHAPES, candidate.shape);
  const bodyColor = oneOf(PET_BODY_COLORS, candidate.bodyColor);
  const accentColor = oneOf(PET_ACCENT_COLORS, candidate.accentColor);
  const face = oneOf(PET_FACES, candidate.face);
  const accessory = oneOf(PET_ACCESSORIES, candidate.accessory);
  const finish = oneOf(PET_FINISHES, candidate.finish);
  const furDensity = oneOf(PET_FUR_DENSITIES, candidate.furDensity) ?? "plush";
  const glow = oneOf(PET_GLOWS, candidate.glow) ?? "soft";
  const vivid = typeof candidate.vivid === "boolean" ? candidate.vivid : false;
  const size = oneOf(PET_SIZES, candidate.size);
  const placement = oneOf(PET_PLACEMENTS, candidate.placement);
  const renderer = candidate.renderer === "2d" ? "2d" : "3d";
  if (!name || !shape || !bodyColor || !accentColor || !face || !accessory || !finish || !size || !placement) return null;
  if (typeof candidate.quiet !== "boolean") return null;
  return { version: 2, name, shape, bodyColor, accentColor, face, accessory, finish, furDensity, glow, vivid, size, placement, renderer, quiet: candidate.quiet };
}

function pick<T>(values: readonly T[]): T {
  return values[Math.floor(Math.random() * values.length)]!;
}

/** A fresh random look, used by "Surprise me". */
export function randomPet(): PetConfig {
  return {
    version: 2,
    name: DEFAULT_PET.name,
    shape: pick(PET_SHAPES),
    bodyColor: pick(PET_BODY_COLORS),
    accentColor: pick(PET_ACCENT_COLORS),
    face: pick(PET_FACES),
    accessory: pick(PET_ACCESSORIES),
    finish: pick(PET_FINISHES),
    furDensity: pick(PET_FUR_DENSITIES),
    glow: "soft",
    vivid: false,
    size: "md",
    placement: "both",
    renderer: "3d",
    quiet: false
  };
}


/** Palette values mirrored for Canvas/CSS fallbacks and glow colours. */
export const PET_BODY_HEX: Record<PetBodyColor, string> = {
  magenta: "#ff4fa3", lemon: "#ffd93d", lime: "#96e34a", azure: "#55b9ff",
  rose: "#ffb3c7", mint: "#a8e6c8", sky: "#9ad7ff", lilac: "#c7b8ff",
  amber: "#ffd28a", coral: "#ff9d8a", snow: "#e9edf2", sand: "#f1dfc0",
  cream: "#f3e3c8", cocoa: "#b98a68", sage: "#b8c9ae"
};

export const PET_ACCENT_HEX: Record<PetAccentColor, string> = {
  ink: "#24212a", rose: "#ff8fae", mint: "#63d6a0", sky: "#64b5ff",
  lilac: "#b28dff", amber: "#ffbe55", coral: "#ff7a64", slate: "#8996a8",
  white: "#f5f5f7"
};
