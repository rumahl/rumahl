import { createRoot } from "react-dom/client";
import { Pet2DCanvas } from "./Pet2DCanvas";
import {
  DEFAULT_PET,
  PET_ACCENT_COLORS,
  PET_ACCESSORIES,
  PET_BODY_COLORS,
  type PetConfig
} from "./pet-model";
import "./pets.css";

/**
 * Dev-only entry used by scripts/generate-pet-previews.mjs.
 *
 * It renders one companion into a small transparent canvas so the static
 * picker thumbnails can be produced ahead of time and shipped as images.
 */
const host = document.getElementById("host");
if (!host) throw new Error("Missing #host");

const root = createRoot(host);

declare global {
  interface Window {
    renderPetPreview?: (pet: PetConfig) => Promise<string>;
    petPreviewJobs?: PetPreviewJob[];
  }
}

export interface PetPreviewJob {
  file: string;
  pet: PetConfig;
}

const base: PetConfig = {
  ...DEFAULT_PET,
  accessory: "none",
  face: "open",
  finish: "fur",
  furDensity: "plush",
  glow: "soft",
  vivid: false
};

window.petPreviewJobs = [
  ...PET_BODY_COLORS.map((bodyColor) => ({
    file: `body-${bodyColor}.png`,
    pet: { ...base, bodyColor, accentColor: "ink" as const }
  })),
  ...PET_ACCENT_COLORS.map((accentColor) => ({
    file: `accent-${accentColor}.png`,
    pet: { ...base, bodyColor: "snow" as const, accentColor, accessory: "bow" as const }
  })),
  ...PET_ACCESSORIES.map((accessory) => ({
    file: `accessory-${accessory}.png`,
    pet: { ...base, bodyColor: "snow" as const, accentColor: "ink" as const, accessory }
  }))
];

window.renderPetPreview = async (pet) => {
  root.render(
    <div style={{ position: "relative", width: 124, height: 124 }}>
      <Pet2DCanvas pet={pet} size="md" />
    </div>
  );
  await new Promise((resolve) => setTimeout(resolve, 600));
  const canvas = host.querySelector("canvas");
  if (!canvas) throw new Error("Preview canvas was not mounted");
  return canvas.toDataURL("image/png");
};

root.render(<p>ready</p>);
