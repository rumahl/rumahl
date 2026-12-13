import type { StoreAppEntry } from "./sources";

export const MAX_PREVIEW_RESULTS = 6;

/**
 * Ranks catalog entries for the topbar live search preview. Results are
 * limited and never mutate the source entry order.
 */
export function previewMatches(
  entries: readonly StoreAppEntry[],
  query: string,
  installedIds: ReadonlySet<string>,
  limit = MAX_PREVIEW_RESULTS
): StoreAppEntry[] {
  const normalized = query.trim().toLocaleLowerCase();
  if (!normalized) return [];
  return entries
    .filter((entry) =>
      `${entry.title} ${entry.id} ${entry.publisher} ${entry.categories.join(" ")}`
        .toLocaleLowerCase()
        .includes(normalized)
    )
    .sort((left, right) => {
      const leftStarts = Number(left.title.toLocaleLowerCase().startsWith(normalized));
      const rightStarts = Number(right.title.toLocaleLowerCase().startsWith(normalized));
      const leftInstalled = installedIds.has(left.id);
      const rightInstalled = installedIds.has(right.id);
      const leftSystem = left.system ? 1 : 0;
      const rightSystem = right.system ? 1 : 0;
      return rightStarts - leftStarts
        || Number(!leftInstalled) - Number(!rightInstalled)
        || rightSystem - leftSystem
        || left.title.localeCompare(right.title);
    })
    .slice(0, Math.max(1, Math.min(limit, MAX_PREVIEW_RESULTS)));
}
