import { createContext, useContext } from "react";

export interface SettingsNavControl {
  open: boolean;
  toggle: () => void;
}

export const SettingsNavContext = createContext<SettingsNavControl | null>(null);

export function useSettingsNav(): SettingsNavControl | null {
  return useContext(SettingsNavContext);
}

/** Simple three-line menu icon for the compact settings rail and phone bar. */
export function SettingsMenuIcon() {
  return <svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" aria-hidden="true">
    <path d="M4 7h16M4 12h16M4 17h16" />
  </svg>;
}
