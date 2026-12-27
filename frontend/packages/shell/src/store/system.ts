import type { StoreAppEntry } from "./sources";

/** A system app or service may only be installed through the official store. */
export function isSystemEntry(entry: Pick<StoreAppEntry, "system">): boolean {
  return entry.system === "app" || entry.system === "service";
}

/** The catalog could not prove that this system package is official rumahl
 * software. Both stores must warn before handing it to the installer. */
export function isUnverifiedSystemEntry(entry: Pick<StoreAppEntry, "system" | "signed">): boolean {
  return isSystemEntry(entry) && entry.signed !== true;
}
