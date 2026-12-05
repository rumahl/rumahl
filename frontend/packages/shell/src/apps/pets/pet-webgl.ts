let cached: boolean | null = null;

/**
 * Whether this browser can show the WebGL companion. The 2D picker only makes
 * sense where the 3D renderer actually runs; on Canvas-only devices the flat
 * companion is already the only option.
 */
export function supportsWebGL(): boolean {
  if (cached !== null) return cached;
  if (typeof document === "undefined") return false;
  try {
    const canvas = document.createElement("canvas");
    cached = Boolean(canvas.getContext("webgl2") ?? canvas.getContext("webgl"));
  } catch {
    cached = false;
  }
  return cached;
}
