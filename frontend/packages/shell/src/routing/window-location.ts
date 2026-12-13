import { createContext, useContext } from "react";

/** The location of the window the calling component is rendered in. */
export const WindowLocationContext = createContext<string | null>(null);

export function useWindowLocation(): string | null {
  return useContext(WindowLocationContext);
}

/** The stable ShellWindow id of the window the calling component renders in. */
export const WindowIdContext = createContext<string | null>(null);

export function useWindowId(): string | null {
  return useContext(WindowIdContext);
}

/**
 * The browser route for a window: a stream companion keeps its own display in
 * the OS window location, but the address bar and the focused route stay on the
 * app's primary window. Without this, focusing or dragging a companion
 * navigates the whole shell to `?display=N` and remounts the stream.
 */
export function primaryWindowLocation(location: string | undefined): string | undefined {
  if (!location) return location;
  const [path, rest = ""] = location.split("?");
  const params = new URLSearchParams(rest.split("#")[0]);
  params.delete("display");
  const query = params.toString();
  return query ? `${path}?${query}` : path;
}

/** Where the address bar goes when a focused window disappears. */
export function closedWindowLocation(
  routeId: string,
  windows: readonly { id: string; location?: string }[]
): string {
  const separator = routeId.indexOf("#display");
  if (separator < 0) return "/";
  const primary = windows.find((window) => window.id === routeId.slice(0, separator));
  return primary ? primaryWindowLocation(primary.location) ?? "/" : "/";
}
