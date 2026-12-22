import type { GridCell } from "./free-grid";

export function desktopGridPrefix(cols: number, rows: number) {
  return `@layout:${cols}x${rows}:`;
}

/** New grid sizes start from the nearest saved layout; only explicit edits save a copy. */
export function desktopGridCells(cells: Record<string, GridCell>, cols: number, rows: number): Record<string, GridCell> {
  const layouts = new Map<string, { cols: number; rows: number; cells: Record<string, GridCell> }>();
  const legacy: Record<string, GridCell> = {};
  for (const [key, cell] of Object.entries(cells)) {
    const match = /^@layout:(\d+)x(\d+):(.+)$/.exec(key);
    if (!match) {
      legacy[key] = cell;
      continue;
    }
    const prefix = desktopGridPrefix(Number(match[1]), Number(match[2]));
    const layout = layouts.get(prefix) ?? { cols: Number(match[1]), rows: Number(match[2]), cells: {} };
    layout.cells[match[3]!] = cell;
    layouts.set(prefix, layout);
  }
  const exact = layouts.get(desktopGridPrefix(cols, rows));
  if (exact) return exact.cells;
  // The old layout had no dimensions. Keep it as a baseline for sizes that
  // have never been edited, even after creating the first size-specific copy.
  if (Object.keys(legacy).length) return legacy;

  let closest: Record<string, GridCell> | undefined;
  let distance = Infinity;
  for (const layout of layouts.values()) {
    const score = Math.abs(layout.cols - cols) + Math.abs(layout.rows - rows);
    if (score >= distance) continue;
    distance = score;
    closest = layout.cells;
  }
  return closest ?? {};
}
