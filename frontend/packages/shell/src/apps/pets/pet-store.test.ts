import { beforeEach, expect, test } from "vitest";
import { DEFAULT_PET } from "./pet-model";
import { deletePet, getPet, savePet, updatePet } from "./pet-store";

beforeEach(() => localStorage.clear());

test("stores one companion per owner", () => {
  expect(getPet("owner-a")).toBeNull();
  expect(savePet("owner-a", { ...DEFAULT_PET, name: "Nova" })).toBe(true);
  expect(getPet("owner-a")).toMatchObject({ name: "Nova" });
  expect(getPet("owner-b")).toBeNull();
});

test("migrates the active pet from the old zoo once", () => {
  localStorage.setItem("rumahl.pets.zoo.v2:demo", JSON.stringify({
    version: 2,
    activeId: "pet-two",
    pets: [
      { id: "pet-one", config: { ...DEFAULT_PET, name: "Pip" } },
      { id: "pet-two", config: { ...DEFAULT_PET, name: "Nova" } }
    ]
  }));
  expect(getPet("demo")).toMatchObject({ name: "Nova" });
  expect(localStorage.getItem("rumahl.pets.v3:demo")).toContain("Nova");
});

test("migrates the old single pet", () => {
  localStorage.setItem("rumahl.pets.v1:demo", JSON.stringify({ ...DEFAULT_PET, version: 1, name: "Pixel" }));
  expect(getPet("demo")).toMatchObject({ name: "Pixel", version: 2 });
});

test("deleting removes the companion and legacy data", () => {
  savePet("demo", { ...DEFAULT_PET, name: "Nova" });
  localStorage.setItem("rumahl.pets.zoo.v2:demo", JSON.stringify({ version: 2, activeId: "a", pets: [{ id: "a", config: { ...DEFAULT_PET, version: 1, name: "Old" } }] }));
  deletePet("demo");
  expect(getPet("demo")).toBeNull();
  expect(localStorage.getItem("rumahl.pets.zoo.v2:demo")).toBeNull();
});

test("ignores invalid storage", () => {
  localStorage.setItem("rumahl.pets.v3:demo", "{broken");
  expect(getPet("demo")).toBeNull();
});

test("patches a stored companion without dropping saved fields", () => {
  savePet("demo", { ...DEFAULT_PET, name: "Nova", bodyColor: "magenta" });
  expect(updatePet("demo", { quiet: true })).toBe(true);
  expect(getPet("demo")).toMatchObject({ name: "Nova", bodyColor: "magenta", quiet: true });
});

test("refuses to persist an invalid companion", () => {
  const invalid = { ...DEFAULT_PET, bodyColor: "charcoal" } as unknown as typeof DEFAULT_PET;
  expect(savePet("demo", invalid)).toBe(false);
  expect(getPet("demo")).toBeNull();
});
