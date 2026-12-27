import { expect, test } from "vitest";
import { isSystemEntry, isUnverifiedSystemEntry } from "./system";

test("recognizes system apps and services", () => {
  expect(isSystemEntry({ system: "app" })).toBe(true);
  expect(isSystemEntry({ system: "service" })).toBe(true);
  expect(isSystemEntry({})).toBe(false);
});

test("only warns when a system package is not proven signed", () => {
  expect(isUnverifiedSystemEntry({ system: "service", signed: false })).toBe(true);
  expect(isUnverifiedSystemEntry({ system: "app" })).toBe(true);
  expect(isUnverifiedSystemEntry({ system: "service", signed: true })).toBe(false);
  expect(isUnverifiedSystemEntry({ signed: false })).toBe(false);
});
