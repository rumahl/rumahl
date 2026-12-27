import type { ComponentProps, DragEvent } from "react";

export interface PageIndicatorProps extends Omit<ComponentProps<"nav">, "aria-label" | "onChange"> {
  label: string;
  pageLabel: (index: number) => string;
  pageCount: number;
  activePage: number;
  onPageChange: (index: number) => void;
  onPageDragOver?: (index: number, event: DragEvent<HTMLButtonElement>) => void;
  onPageDrop?: (index: number, event: DragEvent<HTMLButtonElement>) => void;
}

/** Dot controls for multiple pages. Page indices start at zero. */
export function PageIndicator({
  label, pageLabel, pageCount, activePage, onPageChange, onPageDragOver, onPageDrop, children, className = "", ...props
}: PageIndicatorProps) {
  return <nav {...props} className={`rumahl-page-indicator ${className}`.trim()} aria-label={label}>
    {Array.from({ length: pageCount }, (_, index) => <button key={index} className="rumahl-page-indicator__dot" type="button"
      data-page-index={index}
      aria-label={pageLabel(index)}
      aria-current={index === activePage ? "page" : undefined}
      onClick={() => onPageChange(index)}
      onDragOver={onPageDragOver ? event => onPageDragOver(index, event) : undefined}
      onDrop={onPageDrop ? event => onPageDrop(index, event) : undefined} />)}
    {children}
  </nav>;
}
