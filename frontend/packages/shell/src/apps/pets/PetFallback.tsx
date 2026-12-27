import type { PetConfig } from "./pet-model";

export type PetCanvasSize = PetConfig["size"] | "preview" | "xs";

const HEART = "M60 102C36 84 14 68 14 44a26 26 0 0 1 46-16 26 26 0 0 1 46 16c0 24-22 40-46 58Z";
const CLOUD = "M30 84c-14 0-24-10-24-23 0-12 9-21 20-23 2-17 16-28 33-28 13 0 24 6 30 17 4-2 8-3 13-3 16 0 28 12 28 27 0 2 0 4-1 6 8 4 13 12 13 21 0 14-11 24-25 24H30Z";
const FLOWER = "M60 6c12 0 20 8 22 19 11-4 22 2 25 12 4 11-2 21-12 25 7 9 5 22-5 28-10 6-21 3-27-6-7 9-19 12-29 5-9-6-11-19-4-27-10-4-16-14-12-25 3-10 14-16 25-12 2-11 10-19 22-19Z";
const FROG = "M28 92c-13 0-23-10-23-23 0-15 10-26 25-27 3-19 18-32 38-32 21 0 37 14 39 34 11 4 18 14 18 25 0 13-10 23-23 23H28Z";
const DOG = "M60 18c21 0 36 14 38 34 8 3 12 14 9 26-4 14-12 20-19 17-7 15-20 23-35 23-18 0-31-11-36-27-8 2-15-5-15-18 0-13 8-23 19-23 4-18 18-32 39-32Z";
const CAT = "M27 50c-4-13-4-25 0-34 2-5 8-6 12-2l17 17c3-1 7-1 10 0l16-17c4-4 10-3 12 2 4 9 4 21 0 34 6 8 8 17 7 26-2 19-22 32-51 32S28 95 26 76c-1-9 1-18 1-18 0-3 0-5 0-8Z";

function eyes(face: PetConfig["face"]) {
  if (face === "happy") {
    return <><path d="M34 54q8-8 16 0" /><path d="M70 54q8-8 16 0" /></>;
  }
  if (face === "wink") {
    return <><ellipse cx="42" cy="53" rx="6" ry="7" /><path d="M70 54q8-8 16 0" /></>;
  }
  if (face === "sleepy") {
    return <><path d="M34 55h16" /><path d="M70 55h16" /></>;
  }
  return <><ellipse cx="42" cy="53" rx="6" ry="7" /><ellipse cx="78" cy="53" rx="6" ry="7" /><circle cx="44" cy="51" r="2" fill="#fff" /><circle cx="80" cy="51" r="2" fill="#fff" /></>;
}

/** Flat, dependency-free fallback for browsers without WebGL. */
export function PetFallback({ pet, size = "md" }: { pet: PetConfig; size?: PetCanvasSize }) {
  const frog = pet.shape === "frog";
  return (
    <span className={`pet-fallback pet-fallback--${size} pet-body-color-${pet.bodyColor} pet-accent-color-${pet.accentColor}`}>
      <svg viewBox="0 0 120 120" aria-hidden="true" focusable="false">
        <g fill="var(--pet-body)" stroke="rgb(30 26 30 / .12)" strokeWidth="1.2">
          {pet.shape === "heart" ? <path d={HEART} /> :
            pet.shape === "dog" ? <path d={DOG} /> :
            pet.shape === "cat" ? <path d={CAT} /> :
            pet.shape === "cloud" ? <path d={CLOUD} /> :
            pet.shape === "flower" || pet.shape === "scalloped" ? <path d={FLOWER} /> :
            pet.shape === "triangle" ? <path d="M60 12q8 0 12 9l34 66q4 10-6 10H20q-10 0-6-10l34-66q4-9 12-9Z" /> :
            pet.shape === "capsule" ? <ellipse cx="60" cy="60" rx="50" ry="32" /> :
            pet.shape === "diamond" ? <rect x="20" y="20" width="80" height="80" rx="22" transform="rotate(45 60 60)" /> :
            pet.shape === "butterfly" ? <><ellipse cx="40" cy="40" rx="24" ry="22" /><ellipse cx="80" cy="40" rx="24" ry="22" /><ellipse cx="40" cy="80" rx="24" ry="22" /><ellipse cx="80" cy="80" rx="24" ry="22" /></> :
            frog ? <path d={FROG} /> : <circle cx="60" cy="58" r="44" />}
        </g>
        {frog ? <>
          <circle cx="38" cy="30" r="16" fill="var(--pet-body)" />
          <circle cx="82" cy="30" r="16" fill="var(--pet-body)" />
          <circle cx="38" cy="30" r="11" fill="#fff" />
          <circle cx="82" cy="30" r="11" fill="#fff" />
          <circle cx="38" cy="31" r="6" fill="#221e24" />
          <circle cx="82" cy="31" r="6" fill="#221e24" />
          <circle cx="40" cy="29" r="2" fill="#fff" />
          <circle cx="84" cy="29" r="2" fill="#fff" />
          <path d="M48 82q12 10 24 0" fill="none" stroke="#221e24" strokeWidth="3" strokeLinecap="round" />
        </> : <>
          <g fill="none" stroke="#221e24" strokeWidth="3.2" strokeLinecap="round">{eyes(pet.face)}</g>
          <path d="M56 72q4 4 8 0" fill="none" stroke="#221e24" strokeWidth="2.6" strokeLinecap="round" />
        </>}
        {pet.accessory === "bow" ? <g fill="var(--pet-accent)"><ellipse cx="52" cy="96" rx="10" ry="7" transform="rotate(24 52 96)" /><ellipse cx="68" cy="96" rx="10" ry="7" transform="rotate(-24 68 96)" /><circle cx="60" cy="96" r="4" /></g> : null}
        {pet.accessory === "glasses" ? <g fill="none" stroke="#24212a" strokeWidth="2.4"><circle cx="42" cy="53" r="12" /><circle cx="78" cy="53" r="12" /><path d="M54 53h12" /></g> : null}
        {pet.accessory === "headphones" ? <g fill="none" stroke="#24212a" strokeWidth="5"><path d="M22 56a38 38 0 0 1 76 0" /><rect x="14" y="52" width="12" height="20" rx="6" fill="#24212a" /><rect x="94" y="52" width="12" height="20" rx="6" fill="#24212a" /></g> : null}
        {pet.accessory === "beret" ? <g fill="var(--pet-accent)"><ellipse cx="60" cy="16" rx="30" ry="8" /><circle cx="60" cy="8" r="4" fill="#24212a" /></g> : null}
        {pet.accessory === "flower" ? <g fill="var(--pet-accent)"><circle cx="60" cy="12" r="5" /><circle cx="52" cy="17" r="5" /><circle cx="68" cy="17" r="5" /><circle cx="55" cy="7" r="4" /><circle cx="65" cy="7" r="4" /></g> : null}
        {pet.accessory === "leaf" ? <g fill="#6fbf68"><ellipse cx="60" cy="12" rx="7" ry="10" transform="rotate(24 60 12)" /><ellipse cx="68" cy="6" rx="4" ry="7" transform="rotate(50 68 6)" /></g> : null}
        {pet.accessory === "halo" ? <ellipse cx="60" cy="8" rx="18" ry="5" fill="none" stroke="#ffcf5c" strokeWidth="3" /> : null}
        {pet.accessory === "scarf" ? <g fill="var(--pet-accent)"><path d="M28 92q32 14 64 0v8q-32 12-64 0Z" /><path d="M70 98h10v14l-5-4-5 4Z" /></g> : null}
        {pet.accessory === "star" ? <path d="M60 2l4 9 10 1-7 7 2 10-9-5-9 5 2-10-7-7 10-1Z" fill="#ffcf5c" /> : null}
      </svg>
    </span>
  );
}
