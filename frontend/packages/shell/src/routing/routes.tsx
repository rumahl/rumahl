import { DESIGN_URI, shellLocation } from "./internal";
import { DesignLab } from "../pages/DesignLab";
import type { ReactNode } from "react";
import { matchRoutes, useRoutes, useLocation, type RouteObject } from "react-router";
import { findFirstPartyApp } from "../apps/registry";
import { ActivityPage } from "../pages/ActivityPage";
import { Resolver } from "../pages/Resolver";
import { SettingsPage } from "../pages/SettingsPage";
import { HomePage } from "../pages/HomePage";
import { AppPage } from "../pages/AppPage";
import { StreamPage } from "../pages/StreamPage";
import type { ShellSection } from "../shell-state";
import type { MessageKey } from "../i18n/locales/en";
import { WindowLocationContext } from "./window-location";
export { useWindowLocation } from "./window-location";

export interface ShellRouteHandle {
  section: ShellSection;
  title: MessageKey;
  presentation: "page" | "window";
  /** Let a shell page render its own topbar into the native window titlebar. */
  customTopbar?: boolean;
  /** Keep the custom topbar visible in exclusive fullscreen. */
  customTopbarFullscreen?: boolean;
}
function route(path: string, element: ReactNode, handle: ShellRouteHandle): RouteObject {
  return { id: path, path, element, handle };
}
// Add trusted shell pages here; each app owns its own nested route table.
// API, login, recovery and untrusted app resources are not shell routes.
export const shellRoutes: RouteObject[] = [
  route("/", <HomePage />, { section: "home", title: "nav.home", presentation: "page" }),
  route("/activity", <ActivityPage />, { section: "activity", title: "nav.activity", presentation: "window", customTopbar: true, customTopbarFullscreen: true }),
  route("/settings/*", <SettingsPage />, { section: "settings", title: "nav.settings", presentation: "window" }),
  route("/app/:appId/*", <AppPage />, { section: "apps", title: "route.appUnavailable", presentation: "window" }),
  route("/streams/:sessionId", <StreamPage />, { section: "apps", title: "stream.subtitle", presentation: "window" }),
  route("*", <Resolver />, { section: "home", title: "route.notFound", presentation: "page" })
];
export function describeRoute(location: string) {
  if (shellLocation(location) === DESIGN_URI) return {
    id: "internal:design", section: "settings" as const, title: "command.design" as const,
    presentation: "window" as const, customTopbar: false, customTopbarFullscreen: false, stream: false, appId: undefined, streamTitle: undefined
  };
  const url = new URL(location, "https://shell.invalid");
  const match = matchRoutes(shellRoutes, url.pathname)!.at(-1)!;
  const handle = match.route.handle as ShellRouteHandle;
  const app = match.params.appId ? findFirstPartyApp(match.params.appId) : undefined;
  // A streamed app's extra guest outputs are separate OS windows under the same
  // app icon. The display number is part of the window identity, not a view
  // detail: without it a restored companion window collides with the primary
  // window and can take over its route.
  const display = Number(url.searchParams.get("display") ?? "0");
  const companion = Number.isInteger(display) && display >= 2 ? `#display${display}` : "";
  const editorInstance = match.params.appId === "editor" ? url.searchParams.get("editorWindow") : null;
  const instance = editorInstance && /^[a-f0-9-]{36}$/i.test(editorInstance) ? `#${editorInstance}` : companion;
  return {
    appId: match.params.appId,
    ...handle, title: app?.title ?? handle.title,
    customTopbar: app?.customTopbar ?? handle.customTopbar ?? false,
    customTopbarFullscreen: app?.customTopbarFullscreen ?? handle.customTopbarFullscreen ?? false,
    id: match.params.appId ? `app:${match.params.appId}${instance}` : match.params.sessionId ? `stream:${match.params.sessionId}` : match.route.id!,
    stream: match.params.sessionId !== undefined,
    streamTitle: match.params.sessionId ? url.searchParams.get("title")?.slice(0, 128) : undefined
  };
}
export function ShellRoutes({ location }: { location?: string }) {
  const current = useLocation();
  const target = location ?? current.pathname + current.search + current.hash;
  const internal = shellLocation(target) === DESIGN_URI;
  const element = useRoutes(shellRoutes, internal ? "/" : location);
  return <WindowLocationContext value={target}>{internal ? <DesignLab /> : element}</WindowLocationContext>;
}
