import type { StoreAppInfoBox } from "../store/sources";

/** Extra presentation metadata for native first-party apps. */
export interface FirstPartyAppDetails {
  /** The app is created entirely with AI. */
  ai?: boolean;
  /** Optional notice from the developer for the app detail view. */
  infoBox?: StoreAppInfoBox;
}

const FIRST_PARTY_APP_DETAILS: Readonly<Record<string, FirstPartyAppDetails>> = {
  pets: { ai: true },
};

/** Resolves metadata for short native ids and their `com.rumahl.*` store ids. */
export function firstPartyAppDetails(id: string): FirstPartyAppDetails | undefined {
  return FIRST_PARTY_APP_DETAILS[id]
    ?? FIRST_PARTY_APP_DETAILS[id.replace(/^com\.rumahl\./, "")];
}
