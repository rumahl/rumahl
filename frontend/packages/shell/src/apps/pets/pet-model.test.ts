import { expect, test } from "vitest";
import { DEFAULT_PET, parsePet, randomPet, sanitizePetName } from "./pet-model";

test("parses the current single-companion model", () => {
  expect(parsePet(DEFAULT_PET)).toEqual(DEFAULT_PET);
  expect(parsePet({ ...DEFAULT_PET, name: "  Nova  " })?.name).toBe("Nova");
});

test("migrates the old zoo pet into a dot companion", () => {
  const legacy = {
    version: 1,
    name: "Nova",
    body: "cat",
    bodyColor: "mint",
    accentColor: "rose",
    eyes: "happy",
    accessory: "glasses",
    material: "glass",
    size: "lg",
    placement: "desktop",
    quiet: true
  };
  expect(parsePet(legacy)).toMatchObject({
    version: 2,
    name: "Nova",
    shape: "dot",
    bodyColor: "mint",
    accentColor: "rose",
    face: "happy",
    accessory: "glasses",
    finish: "glossy",
    size: "lg",
    placement: "desktop",
    quiet: true
  });
});

test("rejects unknown values and empty names", () => {
  expect(parsePet({ ...DEFAULT_PET, shape: "dragon" })).toBeNull();
  expect(parsePet({ ...DEFAULT_PET, name: "   " })).toBeNull();
  expect(parsePet({ ...DEFAULT_PET, finish: "metal" })).toBeNull();
  expect(parsePet(null)).toBeNull();
});

test("creates random looks inside the known sets", () => {
  for (let index = 0; index < 20; index += 1) {
    const pet = randomPet();
    expect(parsePet(pet)).toMatchObject({ version: 2, name: "Momo" });
  }
});

test("sanitizes names", () => {
  expect(sanitizePetName("  Momo\n the  dot ")).toBe("Momo the dot");
  expect(sanitizePetName("x".repeat(40))).toHaveLength(24);
});
