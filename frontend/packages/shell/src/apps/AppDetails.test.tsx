import { render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { I18nProvider } from "../i18n";
import { AiBadge, AppInfoBox } from "./AppDetails";

test("renders the AI badge and a developer info box", () => {
  render(<I18nProvider locale="en"><AiBadge /><AppInfoBox info={{ title: "Beta notice", body: "Please **read** this.", tone: "warning" }} /></I18nProvider>);
  expect(screen.getByText("AI")).toBeInTheDocument();
  expect(screen.getByRole("note", { name: "Note from the developer" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Beta notice" })).toBeInTheDocument();
  expect(screen.getByText("read")).toBeInTheDocument();
  expect(screen.getByRole("note")).toHaveAttribute("data-tone", "warning");
});
