import { useSyncExternalStore } from "react";
import { parsePet, sanitizePetName, type PetConfig } from "./pet-model";

/**
 * Device-local single companion, namespaced by account owner id.
 *
 * The old zoo (v2) and single-pet (v1) stores are read once and migrated so an
 * existing companion keeps its name, colours, size and place.
 */
const KEY = "rumahl.pets.v3:";
const LEGACY_ZOO = "rumahl.pets.zoo.v2:";
const LEGACY_PET = "rumahl.pets.v1:";
const listeners = new Set<() => void>();

let cachedOwner: string | null = null;
let cachedRaw: string | null = null;
let cachedPet: PetConfig | null = null;

function emit(): void {
  for (const listener of listeners) listener();
}

function readRaw(owner: string): string | null {
  try {
    return localStorage.getItem(KEY + owner);
  } catch {
    return null;
  }
}

function parse(value: string | null): PetConfig | null {
  if (!value) return null;
  try {
    return parsePet(JSON.parse(value) as unknown);
  } catch {
    return null;
  }
}

function readLegacy(owner: string): PetConfig | null {
  try {
    const zoo = localStorage.getItem(LEGACY_ZOO + owner);
    if (zoo) {
      const parsed: unknown = JSON.parse(zoo);
      if (typeof parsed === "object" && parsed !== null) {
        const record = parsed as Record<string, unknown>;
        const pets = Array.isArray(record.pets) ? record.pets : [];
        const active = pets.find((entry) => {
          return typeof entry === "object" && entry !== null && (entry as Record<string, unknown>).id === record.activeId;
        }) as Record<string, unknown> | undefined;
        const config = active ? parsePet(active.config) : null;
        if (config) return config;
      }
    }
    const single = localStorage.getItem(LEGACY_PET + owner);
    if (single) return parsePet(JSON.parse(single) as unknown);
  } catch {
    return null;
  }
  return null;
}

function persist(owner: string, pet: PetConfig, notify = true): boolean {
  const raw = JSON.stringify(pet);
  try {
    localStorage.setItem(KEY + owner, raw);
    cachedOwner = owner;
    cachedRaw = raw;
    cachedPet = pet;
    if (notify) emit();
    return true;
  } catch {
    return false;
  }
}

/** Reads the companion and performs the one-time legacy migration. */
export function getPet(owner: string | null): PetConfig | null {
  if (!owner || typeof window === "undefined") return null;
  const raw = readRaw(owner);
  if (owner === cachedOwner && raw === cachedRaw) return cachedPet;
  const stored = parse(raw);
  const pet = stored ?? readLegacy(owner);
  if (!stored && pet) {
    persist(owner, pet, false);
    return pet;
  }
  cachedOwner = owner;
  cachedRaw = raw;
  cachedPet = pet;
  return pet;
}

export function savePet(owner: string | null, pet: PetConfig): boolean {
  if (!owner) return false;
  const name = sanitizePetName(pet.name);
  if (!name) return false;
  // Normalise before writing so a stale or partial draft can never poison the
  // stored companion and fall back to the default colours on the next load.
  const parsed = parsePet({ ...pet, name });
  if (!parsed) return false;
  return persist(owner, parsed);
}

/**
 * Patches the stored companion with the latest values, so one view (for
 * example the desktop overlay's quiet toggle) cannot overwrite a colour that
 * another view saved a moment earlier.
 */
export function updatePet(owner: string | null, patch: Partial<PetConfig>): boolean {
  if (!owner) return false;
  const current = getPet(owner);
  if (!current) return false;
  const parsed = parsePet({ ...current, ...patch });
  if (!parsed) return false;
  return persist(owner, parsed);
}

export function deletePet(owner: string | null): void {
  if (!owner) return;
  try {
    localStorage.removeItem(KEY + owner);
    localStorage.removeItem(LEGACY_ZOO + owner);
    localStorage.removeItem(LEGACY_PET + owner);
  } catch {
    // Storage may be unavailable; the in-memory cache still clears.
  }
  cachedOwner = owner;
  cachedRaw = null;
  cachedPet = null;
  emit();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function usePet(owner: string | null): PetConfig | null {
  return useSyncExternalStore(
    subscribe,
    () => getPet(owner),
    () => null
  );
}
