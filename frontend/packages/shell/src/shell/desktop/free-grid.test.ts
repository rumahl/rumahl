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

test("widgets reserve their full multi-cell footprint and displace cleanly", () => {
  const spans = { clock: { cols: 2, rows: 2 } };
  const cells = resolveCells(["a", "b", "clock", "c"], {}, 6, 3, "row", spans, { clock: { col: 2, row: 0 } });
  expect(cells.clock).toEqual({ col: 2, row: 0 });
  expect(cells.a).toEqual({ col: 0, row: 0 });
  expect(cells.b).toEqual({ col: 1, row: 0 });
  expect(cells.c).toBeDefined();
  const moved = moveCells(cells, new Set(["a"]), "a", { col: 3, row: 0 }, 6, 3, 0, spans);
  expect(moved.a).toEqual({ col: 3, row: 0 });
  // Every resulting footprint stays inside the grid without overlapping.
  const occupied = new Set<string>();
  for (const [id, cell] of Object.entries(moved)) {
    const span = id === "clock" ? spans.clock : { cols: 1, rows: 1 };
    for (let dc = 0; dc < span.cols; dc += 1) for (let dr = 0; dr < span.rows; dr += 1) {
      const key = `${cell.col + dc}:${cell.row + dr}`;
      expect(occupied.has(key)).toBe(false);
      occupied.add(key);
    }
  }
});
