import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";

const state = vi.hoisted(() => ({ owner: "demo" as string | null }));

vi.mock("../../i18n", () => ({ useI18n: () => ({ t: (key: string) => key, locale: "en" }) }));
vi.mock("../../preferences/ShellPreferences", () => ({
  useShellPreferences: () => ({ preferences: state.owner ? { ownerId: state.owner } : null })
}));
vi.mock("../../shell/ShellContext", () => ({ useOptionalShell: () => ({ mode: "desktop" }) }));
vi.mock("../../shell/toasts", () => ({ showToast: vi.fn() }));
vi.mock("./pet-webgl", () => ({ supportsWebGL: () => true }));
vi.mock("./PetCanvas", () => ({
  PetCanvas: ({ pet }: { pet: { bodyColor: string } }) => <span data-testid="pet-canvas" data-body={pet.bodyColor} />
}));

import { PetsApp } from "./PetsApp";
import { getPet, updatePet } from "./pet-store";

beforeEach(() => {
  localStorage.clear();
  state.owner = "demo";
  vi.clearAllMocks();
});

test("creates and saves one companion", () => {
  render(<PetsApp />);
  expect(screen.getByRole("heading", { name: "pets.heading" })).toBeInTheDocument();
  expect(screen.getByText("pets.none")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  expect(getPet("demo")).toMatchObject({ name: "Momo", shape: "cloud" });
});

test("edits the shape and saves it", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.shape.heart" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.save" }));
  expect(getPet("demo")).toMatchObject({ shape: "heart" });
});

test("turns on full colour and changes the glow", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("switch", { name: "pets.vivid" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.glow.strong" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.save" }));
  expect(getPet("demo")).toMatchObject({ vivid: true, glow: "strong" });
});

test("changes the fur density", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.furDensity.shaggy" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.save" }));
  expect(getPet("demo")).toMatchObject({ furDensity: "shaggy" });
});

test("deletes the companion and clears the stage", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.deletePet" }));
  expect(getPet("demo")).toBeNull();
  expect(screen.getByText("pets.none")).toBeInTheDocument();
});

test("cannot save without an account or a name", () => {
  state.owner = null;
  const { unmount } = render(<PetsApp />);
  expect(screen.getByText("pets.noOwner")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "pets.create" })).toBeDisabled();
  unmount();

  state.owner = "demo";
  localStorage.clear();
  render(<PetsApp />);
  fireEvent.change(screen.getByRole("textbox", { name: "pets.name" }), { target: { value: "   " } });
  expect(screen.getByRole("button", { name: "pets.create" })).toBeDisabled();
});

test("previews the draft without saving", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.shape.frog" }));
  expect(getPet("demo")).toMatchObject({ shape: "cloud" });
  expect(screen.getByText("pets.unsaved")).toBeInTheDocument();
});

test("shows a pre-rendered image for a colour and applies it on click", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  const magenta = screen.getByRole("button", { name: "pets.color.magenta" });
  expect(magenta.querySelector("img")).toHaveAttribute("src", expect.stringContaining("body-magenta"));
  expect(screen.getByTestId("pet-canvas")).toHaveAttribute("data-body", "snow");
  fireEvent.click(magenta);
  expect(screen.getByTestId("pet-canvas")).toHaveAttribute("data-body", "magenta");
});

test("shows a pre-rendered image for every accessory", () => {
  render(<PetsApp />);
  const bow = screen.getByRole("button", { name: "pets.accessory.bow" });
  expect(bow.querySelector("img")).toHaveAttribute("src", expect.stringContaining("accessory-bow"));
});

test("can switch a 3D companion to the flat 2D look", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("switch", { name: "pets.flatMode" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.save" }));
  expect(getPet("demo")).toMatchObject({ renderer: "2d" });
});

test("keeps unsaved colour edits when the stored companion changes elsewhere", () => {
  render(<PetsApp />);
  fireEvent.click(screen.getByRole("button", { name: "pets.create" }));
  fireEvent.click(screen.getByRole("button", { name: "pets.color.magenta" }));
  act(() => {
    updatePet("demo", { quiet: true });
  });
  expect(screen.getByRole("button", { name: "pets.color.magenta" })).toHaveAttribute("aria-pressed", "true");
  fireEvent.click(screen.getByRole("button", { name: "pets.save" }));
  expect(getPet("demo")).toMatchObject({ bodyColor: "magenta" });
});
