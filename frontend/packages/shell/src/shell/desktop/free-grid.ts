import { useEffect, useState, type RefObject } from "react";
import { useSyncExternalStore } from "react";

/**
 * Shared free-grid model for the launcher springboard and the desktop.
 *
 * Items live on a responsive grid: a cell coordinate `{ col, row }` (not pixels)
 * is stored, so the layout adapts to the container size — changing the window
 * only changes the number of columns/rows, never the stored arrangement.
 * `resolveCells` guarantees two items never share a cell.
 */
export interface GridCell { col: number; row: number; page?: number; span?: GridSpan }

/** How cells are filled for items that have no stored cell. */
export type GridFlow = "row" | "column";

export interface GridMetrics { cols: number; rows: number }

/** Cells occupied by one item; ordinary app icons are 1×1. */
export interface GridSpan { cols: number; rows: number }

/** Column/row count that fits `cellW × cellH` (+ `gap`) into the container. */
export function gridMetrics(width: number, height: number, cellW: number, cellH: number, gap: number): GridMetrics {
  return {
    cols: Math.max(1, Math.floor((width + gap) / (cellW + gap))),
    rows: Math.max(1, Math.floor((height + gap) / (cellH + gap)))
  };
}

function clampCell(cell: GridCell, cols: number, rows: number): GridCell {
  return { col: Math.min(Math.max(0, Math.round(cell.col)), cols - 1), row: Math.min(Math.max(0, Math.round(cell.row)), rows - 1) };
}

/**
 * Assigns a unique, in-bounds cell to every id. Stored cells win (clamped to the
 * grid); on a collision the nearest free cell is used. Unplaced ids fill the
 * remaining cells in `flow` order. Two ids can never end up in the same cell.
 */
export function resolveCells(
  ids: readonly string[],
  stored: Record<string, GridCell>,
  cols: number,
  rows: number,
  flow: GridFlow = "row",
  spans?: Readonly<Record<string, GridSpan>>,
  preferred?: Readonly<Record<string, GridCell>>,
  pageRows = rows
): Record<string, GridCell> {
  const occupied = new Set<string>();
  const result: Record<string, GridCell> = {};
  const key = (cell: GridCell) => `${cell.col}:${cell.row}`;
  const at = (col: number, row: number): GridCell => ({ col, row });
  const order: GridCell[] = [];
  if (flow === "row") for (let row = 0; row < rows; row += 1) for (let col = 0; col < cols; col += 1) order.push(at(col, row));
  else for (let col = 0; col < cols; col += 1) for (let row = 0; row < rows; row += 1) order.push(at(col, row));
  const spanOf = (id: string): GridSpan => {
    const raw = spans?.[id];
    return {
      cols: Math.max(1, Math.min(cols, Math.round(raw?.cols ?? 1) || 1)),
      rows: Math.max(1, Math.min(pageRows, Math.round(raw?.rows ?? 1) || 1))
    };
  };
  const keysOf = (cell: GridCell, span: GridSpan): string[] => {
    const keys: string[] = [];
    for (let dc = 0; dc < span.cols; dc += 1) for (let dr = 0; dr < span.rows; dr += 1) keys.push(key({ col: cell.col + dc, row: cell.row + dr }));
    return keys;
  };
  const fits = (cell: GridCell, span: GridSpan): boolean =>
    cell.col >= 0 && cell.row >= 0 && cell.col + span.cols <= cols && cell.row + span.rows <= rows &&
    cell.row % pageRows + span.rows <= pageRows;
  const free = (cell: GridCell, span: GridSpan): boolean => fits(cell, span) && keysOf(cell, span).every((entry) => !occupied.has(entry));
  const reserve = (cell: GridCell, span: GridSpan) => { for (const entry of keysOf(cell, span)) occupied.add(entry); };
  const nextFree = (span: GridSpan) => order.find((cell) => free(cell, span));
  const nearestFree = (target: GridCell, span: GridSpan): GridCell | undefined => {
    const maxCol = Math.max(0, cols - span.cols);
    const maxRow = Math.max(0, rows - span.rows);
    const start = { col: Math.min(Math.max(0, Math.round(target.col)), maxCol), row: Math.min(Math.max(0, Math.round(target.row)), maxRow) };
    if (free(start, span)) return start;
    let best: GridCell | undefined;
    let bestDistance = Infinity;
    for (const cell of order) {
      if (!free(cell, span)) continue;
      const differentPage = Number(Math.floor(cell.row / pageRows) !== Math.floor(start.row / pageRows));
      const distance = differentPage * (cols + rows) + Math.abs(cell.col - start.col) + Math.abs(cell.row - start.row);
      if (distance < bestDistance) { best = cell; bestDistance = distance; }
    }
    return best;
  };
  // Reserve saved/preferred positions before filling gaps, including lazily loaded files.
  const placed = ids.filter((id) => stored[id] || preferred?.[id]);
  const unplaced = ids.filter((id) => !stored[id] && !preferred?.[id]);
  for (const id of [...placed, ...unplaced]) {
    const span = spanOf(id);
    const target = stored[id] ?? preferred?.[id];
    const cell = target ? nearestFree(target, span) : nextFree(span);
    if (cell) {
      reserve(cell, span);
      result[id] = cell;
    }
  }
  return result;
}

/** The nearest free cell to `target` given a set of already-taken cells. */
export function nearestFreeCell(target: GridCell, taken: readonly GridCell[], cols: number, rows: number): GridCell {
  const occupied = new Set(taken.map((cell) => `${cell.col}:${cell.row}`));
  const start = clampCell(target, cols, rows);
  if (!occupied.has(`${start.col}:${start.row}`)) return start;
  let best = start;
  let bestDistance = Infinity;
  for (let col = 0; col < cols; col += 1) for (let row = 0; row < rows; row += 1) {
    const key = `${col}:${row}`;
    if (occupied.has(key)) continue;
    const distance = Math.abs(col - start.col) + Math.abs(row - start.row);
    if (distance < bestDistance) { best = { col, row }; bestDistance = distance; }
  }
  return best;
}

/** Translate a selection together. Displaced items occupy the vacated cells,
 * even when a page is full. Unrelated tiles never get repacked on a drop. */
export function moveCells(cells: Record<string, GridCell>, ids: ReadonlySet<string>, anchor: string,
  target: GridCell, cols: number, rows: number, firstRow = 0, spans?: Readonly<Record<string, GridSpan>>): Record<string, GridCell> {
  const origin = cells[anchor];
  if (!origin) return cells;
  const moving = Object.keys(cells).filter(id => ids.has(id) || id === anchor);
  const spanOf = (id: string): GridSpan => ({
    cols: Math.max(1, Math.min(cols, Math.round(spans?.[id]?.cols ?? 1) || 1)),
    rows: Math.max(1, Math.min(rows, Math.round(spans?.[id]?.rows ?? 1) || 1))
  });
  const hasFootprint = Object.keys(cells).some((id) => {
    const span = spanOf(id);
    return span.cols > 1 || span.rows > 1;
  });
  let dx = target.col - origin.col, dy = target.row - origin.row;
  for (const id of moving) {
    const cell = cells[id]!;
    const span = spanOf(id);
    dx = Math.max(-cell.col, Math.min(dx, cols - cell.col - span.cols));
    dy = Math.max(firstRow - cell.row, Math.min(dy, firstRow + rows - cell.row - span.rows));
  }
  if (!dx && !dy) return cells;
  const result = { ...cells };
  const key = (cell: GridCell) => cell.col + ":" + cell.row;
  if (!hasFootprint) {
    // Fast path for ordinary 1×1 items: displaced items swap into the exact
    // vacated cells, matching the original springboard behaviour.
    const reserved = new Set<string>();
    for (const id of moving) {
      const cell = cells[id]!;
      const shifted = { col: cell.col + dx, row: cell.row + dy };
      result[id] = shifted;
      reserved.add(key(shifted));
    }
    const vacated = moving.map(id => cells[id]!).filter(cell => !reserved.has(key(cell)));
    for (const [id, cell] of Object.entries(cells)) {
      if (result[id] === cell && reserved.has(key(cell))) result[id] = vacated.shift()!;
    }
    return result;
  }
  const cellsOf = (cell: GridCell, span: GridSpan): string[] => {
    const keys: string[] = [];
    for (let dc = 0; dc < span.cols; dc += 1) for (let dr = 0; dr < span.rows; dr += 1) keys.push(key({ col: cell.col + dc, row: cell.row + dr }));
    return keys;
  };
  const occupied = new Set<string>();
  const reserve = (cell: GridCell, span: GridSpan) => { for (const entry of cellsOf(cell, span)) occupied.add(entry); };
  const free = (cell: GridCell, span: GridSpan): boolean =>
    cell.col >= 0 && cell.row >= 0 && cell.col + span.cols <= cols &&
    cell.row % rows + span.rows <= rows &&
    cellsOf(cell, span).every((entry) => !occupied.has(entry));
  for (const id of moving) {
    const shifted = { col: cells[id]!.col + dx, row: cells[id]!.row + dy };
    result[id] = shifted;
    reserve(shifted, spanOf(id));
  }
  const stationary = Object.keys(cells).filter((id) => !moving.includes(id));
  const conflicts: string[] = [];
  for (const id of stationary) {
    const cell = cells[id]!;
    const span = spanOf(id);
    if (cellsOf(cell, span).some((entry) => occupied.has(entry))) conflicts.push(id);
    else reserve(cell, span);
  }
  for (const id of conflicts) {
    const cell = cells[id]!;
    const span = spanOf(id);
    let best: GridCell | null = null;
    let bestDistance = Infinity;
    for (let col = 0; col <= cols - span.cols; col += 1) {
      const sourcePage = Math.floor(origin.row / rows) * rows;
      const pageStarts = sourcePage === firstRow ? [firstRow] : [firstRow, sourcePage];
      for (const pageStart of pageStarts) for (let row = pageStart; row <= pageStart + rows - span.rows; row += 1) {
        const candidate = { col, row };
        if (!free(candidate, span)) continue;
        const distance = Math.abs(col - cell.col) + Math.abs(row - cell.row);
        if (distance < bestDistance) { best = candidate; bestDistance = distance; }
      }
    }
    if (!best) return cells;
    reserve(best, span);
    result[id] = best;
  }
  return result;
}

const EMPTY: Record<string, GridCell> = {};

export interface CellStore {
  get: () => Record<string, GridCell>;
  subscribe: (listener: () => void) => () => void;
  use: () => Record<string, GridCell>;
  clear: () => void;
  setMany: (positions: Record<string, GridCell>) => void;
  set: (id: string, cell: GridCell | null) => void;
  setSpan: (id: string, span: GridSpan) => void;
}

/** A localStorage-backed store of per-item grid cells. */
export function createCellStore(storageKey: string): CellStore {
  const listeners = new Set<() => void>();
  let cells: Record<string, GridCell> = (() => {
    if (typeof localStorage === "undefined") return {};
    try {
      const raw = localStorage.getItem(storageKey);
      const parsed: unknown = raw ? JSON.parse(raw) : {};
      return parsed && typeof parsed === "object" ? parsed as Record<string, GridCell> : {};
    } catch { return {}; }
  })();
  const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener); }; };
  function persist(next: Record<string, GridCell>) {
    cells = next;
    if (typeof localStorage !== "undefined") { try { localStorage.setItem(storageKey, JSON.stringify(cells)); } catch { /* ignore */ } }
    for (const listener of listeners) listener();
  }
  function keepSpan(id: string, cell: GridCell): GridCell {
    const span = cells[id]?.span;
    return span ? { span, ...cell } : cell;
  }
  return {
    get: () => cells,
    clear: () => persist({}),
    setMany: positions => persist({
      ...cells,
      ...Object.fromEntries(Object.entries(positions).map(([id, cell]) => [id, keepSpan(id, cell)]))
    }),
    subscribe,
    use: () => useSyncExternalStore(subscribe, () => cells, () => EMPTY),
    set: (id, cell) => {
      const next = { ...cells };
      if (cell) next[id] = keepSpan(id, cell); else delete next[id];
      persist(next);
    },
    setSpan: (id, span) => {
      if (cells[id]) persist({ ...cells, [id]: { ...cells[id], span } });
    }
  };
}

/** Measures an element's content box and keeps it in sync on resize. */
export function useGridSize(ref: RefObject<HTMLElement | null>, mounted = true): { width: number; height: number } {
  const [size, setSize] = useState({ width: 0, height: 0 });
  useEffect(() => {
    const element = ref.current;
    if (!mounted || !element) return;
    const measure = () => {
      const style = getComputedStyle(element);
      const padX = (Number.parseFloat(style.paddingLeft) || 0) + (Number.parseFloat(style.paddingRight) || 0);
      const padY = (Number.parseFloat(style.paddingTop) || 0) + (Number.parseFloat(style.paddingBottom) || 0);
      setSize({ width: Math.max(0, element.clientWidth - padX), height: Math.max(0, element.clientHeight - padY) });
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref, mounted]);
  return size;
}
