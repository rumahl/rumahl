const GLYPHS: Record<string, readonly string[]> = {
  nap: ["z", "z", "z", "z"],
  meditate: ["✦", "·", "✦", "·"],
  dance: ["♪", "♫", "♪", "♫"],
  sing: ["♪", "♫", "♪", "♫"],
  talk: ["·", "•", "·", "•"],
  pet: ["♥", "♥", "♥", "♥"],
  feed: ["●", "●", "●", "●"],
  play: ["✦", "·", "✦", "·"],
  bath: ["○", "·", "○", "·"],
  spin: ["◌", "·", "◌", "·"],
  peek: ["·", "✦", "·", "·"],
  stretch: ["✦", "·", "·", "·"],
  custom: ["✦", "·", "✦", "·"]
};

/** Small, continuous effects around the companion (Zzz, notes, sparkles). */
export function PetEffects({kind, sustained, quiet}: {kind?: string | null; sustained?: boolean; quiet?: boolean}) {
  if (!kind) return null;
  const glyphs = GLYPHS[kind] ?? GLYPHS.custom!;
  return <span
    className={`pet-overlay__effects pet-overlay__effects--${kind}${sustained ? " is-sustained" : ""}${quiet ? " is-quiet" : ""}`}
    aria-hidden="true"
  >
    {glyphs.map((glyph, index) => <i key={`${glyph}-${index}`}>{glyph}</i>)}
  </span>;
}
