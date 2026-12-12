import { expect, test } from "vitest";
import { moveCells, resolveCells } from "./free-grid";

test("moving a group preserves spacing and only swaps the occupied destination cells", () => {
  const cells = resolveCells(["a", "b", "c", "d", "e", "f"], {}, 3, 2);
  const moved = moveCells(cells, new Set(["a", "b"]), "a", { col: 2, row: 1 }, 3, 2);
  expect(moved).toEqual({ a: cells.e, b: cells.f, c: cells.c, d: cells.d, e: cells.a, f: cells.b });
});

test("saved file positions survive a delayed desktop listing", () => {
  const saved = { "file:new": { col: 0, row: 0 } };
  const cells = resolveCells(["files", "folder:work", "file:new"], saved, 2, 2, "column");
  expect(cells["file:new"]).toEqual(saved["file:new"]);
  expect(cells.files).toEqual({ col: 0, row: 1 });
  expect(cells["folder:work"]).toEqual({ col: 1, row: 0 });
});
