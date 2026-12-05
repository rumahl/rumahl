import { render, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { DEFAULT_PET } from "./pet-model";
import { PetCanvas } from "./PetCanvas";

test("falls back to the flat pet when WebGL is unavailable", async () => {
  const { container } = render(<PetCanvas pet={{ ...DEFAULT_PET, shape: "heart", bodyColor: "mint" }} size="md" />);
  await waitFor(() => expect(container.querySelector(".pet-fallback svg")).not.toBeNull(), { timeout: 5_000 });
  expect(container.querySelector(".pet-canvas--md")).not.toBeNull();
});

test("keeps the stage when a reaction is requested", async () => {
  const { container, rerender } = render(<PetCanvas pet={DEFAULT_PET} size="preview" />);
  rerender(<PetCanvas pet={{ ...DEFAULT_PET, face: "happy" }} size="preview" motion={{ kind: "spin", nonce: 2 }} />);
  await waitFor(() => expect(container.querySelector(".pet-canvas--preview")).not.toBeNull());
});
