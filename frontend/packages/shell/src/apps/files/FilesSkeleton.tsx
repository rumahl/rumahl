import type { CSSProperties } from "react";

/** Shape-matched loading placeholders for the grid and list file views. */
export function FilesSkeleton({ view, hostView = false, count }: {
  view: "grid" | "list";
  hostView?: boolean;
  count?: number;
}) {
  if (view === "list") {
    const rows = count ?? 8;
    return <div className={`files-skeleton files-skeleton--list${hostView ? "" : " files-skeleton--no-modified"}`} aria-hidden="true">
      <div className="files-skeleton__list-head">
        <span className="files-skeleton__heading files-skeleton__heading--name" />
        <span className="files-skeleton__heading" />
        <span className="files-skeleton__heading" />
        {hostView ? <span className="files-skeleton__heading" /> : null}
        <span className="files-skeleton__heading files-skeleton__heading--action" />
      </div>
      <div className="files-skeleton__rows">
        {Array.from({ length: rows }).map((_, index) => <div key={index} className="files-skeleton__row"
          style={{ "--skeleton-delay": `${Math.min(index, 7) * 55}ms` } as CSSProperties}>
          <span className="files-skeleton__row-name">
            <span className="files-skeleton__row-icon" />
            <span className="files-skeleton__line files-skeleton__line--name" />
          </span>
          <span className="files-skeleton__line files-skeleton__line--cell" />
          <span className="files-skeleton__line files-skeleton__line--cell" />
          {hostView ? <span className="files-skeleton__line files-skeleton__line--cell" /> : null}
          <span className="files-skeleton__row-action" />
        </div>)}
      </div>
    </div>;
  }
  const tiles = count ?? 12;
  return <div className="files-skeleton files-skeleton--grid" aria-hidden="true">
    {Array.from({ length: tiles }).map((_, index) => <div key={index} className="files-skeleton__tile"
      style={{ "--skeleton-delay": `${Math.min(index, 11) * 45}ms` } as CSSProperties}>
      <span className="files-skeleton__icon" />
      <span className="files-skeleton__line files-skeleton__line--name" />
      <span className="files-skeleton__line files-skeleton__line--detail" />
    </div>)}
  </div>;
}
