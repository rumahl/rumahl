import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, test } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";

test("wallpaper page previews and applies bundled wallpapers", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/wallpaper" />);
  expect(await screen.findByRole("heading", { name: "Wallpaper" })).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Desktop preview" })).toBeInTheDocument();
  expect(screen.queryByText(/Replace picture/i)).toBeNull();
  expect(screen.getByRole("button", { name: "Choose from Files…" })).toBeInTheDocument();
  const sunset = screen.getByRole("button", { name: "Sunset" });
  fireEvent.click(sunset);
  expect(sunset).toHaveAttribute("aria-pressed", "true");
  await waitFor(() => expect(document.documentElement.style.getPropertyValue("--rumahl-ui-texture-wallpaper")).toBe("linear-gradient(160deg, #1a2a6c, #b21f1f, #fdbb2d)"));
});
