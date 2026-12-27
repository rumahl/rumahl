import { useId } from "react";

const cornerPaths = {
  nw: "M 0 50 A 50 50 0 0 1 50 0",
  ne: "M 50 0 A 50 50 0 0 1 100 50",
  se: "M 100 50 A 50 50 0 0 1 50 100",
  sw: "M 50 100 A 50 50 0 0 1 0 50"
};

type Corner = keyof typeof cornerPaths;

export function isResizeCorner(edge: string): edge is Corner {
  return Object.hasOwn(cornerPaths, edge);
}

/** Shared corner shape for a window edge or a widget resize button. */
export function ResizeCorner({ corner, className, glass = false }: { corner: Corner; className: string; glass?: boolean }) {
  const maskId = useId();
  if (!glass) return <svg className={className} viewBox="0 0 100 100" aria-hidden="true">
    <path d={cornerPaths[corner]} vectorEffect="non-scaling-stroke" />
  </svg>;

  return <span className={className} aria-hidden="true">
    <svg className="resize-corner-mask" width="0" height="0">
      <defs>
        <mask id={maskId} maskContentUnits="objectBoundingBox">
          <path d={cornerPaths[corner]} transform="translate(.10 .10) scale(.8) scale(.01)"
            fill="none" stroke="white" strokeWidth="22" strokeLinecap="round" />
        </mask>
      </defs>
    </svg>
    <span className="resize-corner-glass rumahl-glass-host" data-glass-material="widget"
      ref={element => { if (element) element.style.mask = `url("#${maskId}")`; }} />
  </span>;
}
