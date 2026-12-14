import { useCallback, useState } from "react";

/**
 * App artwork shared by the OS and Store.
 *
 * The public store derives a per-app accent from the app icon. The native
 * Store fetches icons through the same-origin image bridge, so the same
 * sampling works here. In the static demo the artwork is loaded directly from
 * the public store and the canvas is tainted; sampling then fails quietly and
 * the card keeps its category tone.
 */

const hues = new Map<string, number | null>();

function clearTone(scope: HTMLElement | null): void {
  if (!scope) return;
  scope.removeAttribute("data-hue");
  scope.style.removeProperty("--app-hue");
}

function colorScopes(image: HTMLImageElement): (HTMLElement | null)[] {
  return [image.closest<HTMLElement>("[data-app-icon]"), image.closest<HTMLElement>("[data-app-accent]")];
}

/** Opaque share of a 32×32 thumbnail. Icons with a real background are close
 * to 1; transparent logos are lower and need the inset frame. */
function iconCoverage(image: HTMLImageElement): number {
  try {
    const canvas = document.createElement("canvas");
    canvas.width = 32;
    canvas.height = 32;
    const context = canvas.getContext("2d", { willReadFrequently: true });
    if (!context) return 1;
    context.drawImage(image, 0, 0, 32, 32);
    const { data } = context.getImageData(0, 0, 32, 32);
    let opaque = 0;
    for (let index = 3; index < data.length; index += 4) {
      if (data[index]! > 220) opaque += 1;
    }
    return opaque / (32 * 32);
  } catch {
    return 1;
  }
}

function iconHue(image: HTMLImageElement): number | null {
  const canvas = document.createElement("canvas");
  canvas.width = 32;
  canvas.height = 32;
  const context = canvas.getContext("2d");
  if (!context) return null;

  try {
    context.drawImage(image, 0, 0, 32, 32);
    const { data } = context.getImageData(0, 0, 32, 32);
    const bins = Array.from({ length: 24 }, () => ({ weight: 0, hue: 0 }));
    for (let index = 0; index < data.length; index += 4) {
      const red = data[index]! / 255;
      const green = data[index + 1]! / 255;
      const blue = data[index + 2]! / 255;
      const max = Math.max(red, green, blue);
      const min = Math.min(red, green, blue);
      const chroma = max - min;
      const alpha = data[index + 3]! / 255;
      if (chroma < 0.11 || max < 0.18 || alpha < 0.55) continue;
      let segment = (red - green) / chroma + 4;
      if (max === red) segment = (green - blue) / chroma;
      else if (max === green) segment = (blue - red) / chroma + 2;
      const hue = (segment * 60 + 360) % 360;
      const bin = bins[Math.floor(hue / 15)]!;
      const weight = chroma * chroma * alpha;
      bin.weight += weight;
      bin.hue += weight * hue;
    }
    let best = 0;
    const score = (index: number) => bins[index]!.weight + 0.5 * (bins[(index + 23) % 24]!.weight + bins[(index + 1) % 24]!.weight);
    for (let index = 1; index < bins.length; index++) {
      if (score(index) > score(best)) best = index;
    }
    if (score(best) < 2) return null;
    const { weight, hue } = bins[best]!;
    return weight ? Math.round(hue / weight) : best * 15 + 7;
  } catch {
    return null;
  }
}

export function AppIconImage({ src, className, loading, onError }: {
  src: string;
  className?: string;
  loading?: "eager" | "lazy";
  onError?: () => void;
}) {
  const [fit, setFit] = useState<"cover" | "contain">("cover");

  const applyColor = useCallback((image: HTMLImageElement) => {
    const scopes = colorScopes(image);
    if (!scopes.some(Boolean)) return;
    const key = image.currentSrc || image.src;
    const hue = hues.has(key) ? hues.get(key) : iconHue(image);
    hues.set(key, hue ?? null);
    for (const scope of scopes) {
      if (!scope) continue;
      if (hue == null) {
        clearTone(scope);
      } else {
        scope.setAttribute("data-hue", "true");
        scope.style.setProperty("--app-hue", String(hue));
      }
    }
  }, []);

  const prepare = useCallback((image: HTMLImageElement | null) => {
    if (!image?.complete || !image.naturalWidth) return;
    const ratio = image.naturalWidth / image.naturalHeight;
    const square = Number.isFinite(ratio) && Math.abs(ratio - 1) <= 0.03;
    setFit(square && iconCoverage(image) >= 0.82 ? "cover" : "contain");
    applyColor(image);
  }, [applyColor]);

  return <img
    className={className ? `app-icon-image ${className}` : "app-icon-image"}
    ref={prepare}
    src={src}
    alt=""
    data-fit={fit}
    loading={loading}
    draggable={false}
    onLoad={(event) => prepare(event.currentTarget)}
    onError={(event) => {
      colorScopes(event.currentTarget).forEach(clearTone);
      onError?.();
    }}
  />;
}
