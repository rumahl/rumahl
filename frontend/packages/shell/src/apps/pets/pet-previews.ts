import type { PetAccentColor, PetAccessory, PetBodyColor } from "./pet-model";

import accentAmber from "./previews/accent-amber.png";
import accentCoral from "./previews/accent-coral.png";
import accentInk from "./previews/accent-ink.png";
import accentLilac from "./previews/accent-lilac.png";
import accentMint from "./previews/accent-mint.png";
import accentRose from "./previews/accent-rose.png";
import accentSky from "./previews/accent-sky.png";
import accentSlate from "./previews/accent-slate.png";
import accentWhite from "./previews/accent-white.png";

import bodyAmber from "./previews/body-amber.png";
import bodyAzure from "./previews/body-azure.png";
import bodyCocoa from "./previews/body-cocoa.png";
import bodyCoral from "./previews/body-coral.png";
import bodyCream from "./previews/body-cream.png";
import bodyLemon from "./previews/body-lemon.png";
import bodyLilac from "./previews/body-lilac.png";
import bodyLime from "./previews/body-lime.png";
import bodyMagenta from "./previews/body-magenta.png";
import bodyMint from "./previews/body-mint.png";
import bodyRose from "./previews/body-rose.png";
import bodySage from "./previews/body-sage.png";
import bodySand from "./previews/body-sand.png";
import bodySky from "./previews/body-sky.png";
import bodySnow from "./previews/body-snow.png";

import accessoryBeret from "./previews/accessory-beret.png";
import accessoryBow from "./previews/accessory-bow.png";
import accessoryFlower from "./previews/accessory-flower.png";
import accessoryGlasses from "./previews/accessory-glasses.png";
import accessoryHalo from "./previews/accessory-halo.png";
import accessoryHeadphones from "./previews/accessory-headphones.png";
import accessoryLeaf from "./previews/accessory-leaf.png";
import accessoryNone from "./previews/accessory-none.png";
import accessoryScarf from "./previews/accessory-scarf.png";
import accessoryStar from "./previews/accessory-star.png";

/**
 * Pre-rendered picker thumbnails.
 *
 * `scripts/generate-pet-previews.mjs` renders the real Canvas-2D companion once
 * per option and writes these PNGs; the studio only loads the files, so opening
 * the colour or accessory grid never spins up a renderer per choice.
 */
export const PET_BODY_PREVIEWS: Record<PetBodyColor, string> = {
  magenta: bodyMagenta,
  lemon: bodyLemon,
  lime: bodyLime,
  azure: bodyAzure,
  rose: bodyRose,
  mint: bodyMint,
  sky: bodySky,
  lilac: bodyLilac,
  amber: bodyAmber,
  coral: bodyCoral,
  snow: bodySnow,
  sand: bodySand,
  cream: bodyCream,
  cocoa: bodyCocoa,
  sage: bodySage
};

export const PET_ACCENT_PREVIEWS: Record<PetAccentColor, string> = {
  ink: accentInk,
  rose: accentRose,
  mint: accentMint,
  sky: accentSky,
  lilac: accentLilac,
  amber: accentAmber,
  coral: accentCoral,
  slate: accentSlate,
  white: accentWhite
};

export const PET_ACCESSORY_PREVIEWS: Record<PetAccessory, string> = {
  none: accessoryNone,
  glasses: accessoryGlasses,
  headphones: accessoryHeadphones,
  bow: accessoryBow,
  beret: accessoryBeret,
  flower: accessoryFlower,
  halo: accessoryHalo,
  leaf: accessoryLeaf,
  scarf: accessoryScarf,
  star: accessoryStar
};
