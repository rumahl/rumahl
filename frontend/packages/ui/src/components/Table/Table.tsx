import type { KeyboardEvent, MouseEvent, ReactNode } from "react";

export type TableRow = Record<string, unknown>;

export type TableSortDirection = "ascending" | "descending" | "none";

export interface TableColumn {
  key: string;
  header: ReactNode;
  /** Custom cell; defaults to `row[key]`. */
  render?: (row: TableRow) => ReactNode;
  align?: "start" | "center" | "end";
  /** Sortable header state and click handler. */
  sort?: TableSortDirection | undefined;
  onSort?: (() => void) | undefined;
}

export interface TableProps {
  columns: readonly TableColumn[];
  rows: readonly TableRow[];
  /** Stable row key; falls back to the index. */
  getRowKey?: (row: TableRow, index: number) => string;
  caption?: string;
  /** Zebra striping for scanability. */
  striped?: boolean;
  className?: string;
  /** Selected row keys; marks rows as selectable and aria-selected. */
  selectedKeys?: ReadonlySet<string>;
  onRowClick?: (key: string, event: MouseEvent<HTMLTableRowElement> | KeyboardEvent<HTMLTableRowElement>) => void;
}

/** Data table with a styled header, hover rows and an optional striped variant. */
export function Table({ columns, rows, getRowKey, caption, striped, className = "", selectedKeys, onRowClick }: TableProps) {
  return (
    <div className={`rumahl-table-wrap ${className}`}>
      <table className="rumahl-table" data-variant={striped ? "striped" : undefined}>
        {caption ? <caption>{caption}</caption> : null}
      <thead>
        <tr>
          {columns.map((column) => (
            <th key={column.key} scope="col" aria-sort={column.sort} style={column.align ? { textAlign: column.align } : undefined}>
              {column.onSort
                ? <button type="button" className="rumahl-table__sort" onClick={column.onSort}>
                    {column.header}
                    <span className="rumahl-table__sortIcon" aria-hidden="true">{column.sort === "ascending" ? "▲" : column.sort === "descending" ? "▼" : "↕"}</span>
                  </button>
                : column.header}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {rows.map((row, index) => {
          const key = getRowKey ? getRowKey(row, index) : String(index);
          const selected = selectedKeys?.has(key) === true;
          return <tr
            key={key}
            className={selected ? "is-selected" : undefined}
            aria-selected={selectedKeys ? selected : undefined}
            tabIndex={onRowClick ? 0 : undefined}
            onClick={onRowClick ? (event) => onRowClick(key, event) : undefined}
            onKeyDown={onRowClick ? (event) => {
              if (event.key === "Enter" || event.key === " ") {
                event.preventDefault();
                onRowClick(key, event);
              }
            } : undefined}
          >
            {columns.map((column) => (
              <td
                key={column.key}
                data-label={typeof column.header === "string" ? column.header : undefined}
                style={column.align ? { textAlign: column.align } : undefined}
              >
                {column.render ? column.render(row) : (row[column.key] as ReactNode)}
              </td>
            ))}
          </tr>;
        })}
        </tbody>
      </table>
    </div>
  );
}
