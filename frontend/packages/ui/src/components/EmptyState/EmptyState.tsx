import type { HTMLAttributes, ReactNode } from "react";

export interface EmptyStateProps extends Omit<HTMLAttributes<HTMLDivElement>, "title"> {
  title: string;
  description?: ReactNode;
  icon?: ReactNode;
  action?: ReactNode;
  /** Announce changes to filtered results without moving keyboard focus. */
  announce?: boolean;
}

export function EmptyState({ title, description, icon, action, announce = false, className = "", ...props }: EmptyStateProps) {
  return <div {...props} className={`rumahl-empty-state ${className}`.trim()}>
    {icon ? <span className="rumahl-empty-state__icon" aria-hidden="true">{icon}</span> : null}
    <div role={announce ? "status" : undefined}>
      <p className="rumahl-empty-state__title">{title}</p>
      {description ? <div className="rumahl-empty-state__description">{description}</div> : null}
    </div>
    {action ? <div className="rumahl-empty-state__action">{action}</div> : null}
  </div>;
}
