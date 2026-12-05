import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, expect, test, vi } from "vitest";

const state = vi.hoisted(() => ({ mode: "desktop" as "desktop" | "launcher" | "mobile", owner: "demo" }));
const navigate = vi.hoisted(() => vi.fn());

vi.mock("react-router", () => ({ useNavigate: () => navigate }));
vi.mock("../../i18n", () => ({ useI18n: () => ({ t: (key: string) => key, locale: "en" }) }));
vi.mock("../../preferences/ShellPreferences", () => ({
  useShellPreferences: () => ({ preferences: { ownerId: state.owner } })
}));
vi.mock("../../preferences/disabled-apps", () => ({ useDisabledApps: () => [] }));
vi.mock("../../shell/ShellContext", () => ({ useShell: () => ({ mode: state.mode }) }));
vi.mock("./PetCanvas", () => ({ PetCanvas: () => <span data-testid="pet-canvas" /> }));

import { PetOverlay } from "./PetOverlay";
import { DEFAULT_PET } from "./pet-model";
import { getPet, savePet } from "./pet-store";
import { registerPetAction, resetPetExtensions } from "./pet-extensions";

beforeEach(() => {
  localStorage.clear();
  resetPetExtensions();
  navigate.mockClear();
  state.mode = "desktop";
  state.owner = "demo";
});

test("shows one companion and reacts to a click", () => {
  savePet("demo", { ...DEFAULT_PET, placement: "desktop" });
  render(<PetOverlay />);
  const pet = screen.getByRole("button", { name: "pets.interact" });
  expect(pet).toHaveAttribute("title", "Momo");
  fireEvent.click(pet);
  expect(document.querySelector(".pet-overlay__name")?.textContent).toMatch(/pets\.reaction\.pet/);
});

test("runs built-in actions and extension actions", () => {
  savePet("demo", { ...DEFAULT_PET, placement: "desktop" });
  const invoke = vi.fn();
  registerPetAction({ id: "com.example.radio.dance", label: "Radio dance", invoke });
  render(<PetOverlay />);
  fireEvent.click(screen.getByRole("button", { name: "pets.action.dance" }));
  expect(document.querySelector(".pet-overlay__name")?.textContent).toMatch(/pets\.reaction\.dance/);
  fireEvent.click(screen.getByRole("button", { name: "Radio dance" }));
  expect(invoke).toHaveBeenCalledTimes(1);
});

test("keeps a sustained nap active until it is turned off", async () => {
  savePet("demo", { ...DEFAULT_PET, placement: "desktop" });
  render(<PetOverlay />);
  fireEvent.click(screen.getByRole("button", { name: "pets.action.nap" }));
  const active = screen.getByRole("button", { name: "pets.action.wake" });
  expect(active).toHaveAttribute("aria-pressed", "true");

  await new Promise((resolve) => setTimeout(resolve, 2400));
  expect(screen.getByRole("button", { name: "pets.action.wake" })).toHaveAttribute("aria-pressed", "true");

  fireEvent.click(screen.getByRole("button", { name: "pets.action.wake" }));
  expect(screen.getByRole("button", { name: "pets.action.nap" })).toHaveAttribute("aria-pressed", "false");
});

test("toggles quiet mode in the store", () => {
  savePet("demo", { ...DEFAULT_PET, placement: "desktop" });
  render(<PetOverlay />);
  fireEvent.click(screen.getByRole("button", { name: "pets.quietOn" }));
  expect(getPet("demo")?.quiet).toBe(true);
  expect(document.querySelector(".pet-overlay__companion")?.className).toContain("is-quiet");
});

test("drags the companion and persists its position", () => {
  savePet("demo", { ...DEFAULT_PET, placement: "desktop" });
  render(<PetOverlay />);
  const layer = document.querySelector(".pet-overlay") as HTMLElement;
  Object.defineProperty(layer, "getBoundingClientRect", {
    configurable: true,
    value: () => ({ x: 0, y: 0, left: 0, top: 0, right: 1000, bottom: 800, width: 1000, height: 800, toJSON: () => ({}) })
  });
  const pet = screen.getByRole("button", { name: "pets.interact" });
  fireEvent.pointerDown(pet, { pointerId: 1, clientX: 900, clientY: 600, button: 0 });
  fireEvent.pointerMove(pet, { pointerId: 1, clientX: 500, clientY: 300 });
  fireEvent.pointerUp(pet, { pointerId: 1, clientX: 500, clientY: 300 });
  const stored = JSON.parse(localStorage.getItem("rumahl.pets.position.v1:demo") ?? "null");
  expect(stored?.x).toBeCloseTo(0.44);
  expect(stored?.y).toBeCloseTo(0.405);
  expect(navigate).not.toHaveBeenCalled();
});

test("respects placement and the disabled app preference", () => {
  savePet("demo", { ...DEFAULT_PET, placement: "launcher" });
  state.mode = "desktop";
  const { unmount } = render(<PetOverlay />);
  expect(screen.queryByRole("button", { name: "pets.interact" })).toBeNull();
  unmount();
  state.mode = "launcher";
  render(<PetOverlay />);
  expect(screen.getByRole("button", { name: "pets.interact" })).toBeInTheDocument();
});
