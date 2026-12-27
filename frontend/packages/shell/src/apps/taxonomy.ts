import type { InstalledApp } from "./client";

/** Product taxonomy for installed apps and system components. */
export type AppCategory = "native" | "server" | "linuxRuntime" | "systemApp" | "systemService";

export function appCategory(app: Pick<InstalledApp, "runtime" | "lifecycle" | "system">): AppCategory {
  if (app.system === "service") return "systemService";
  if (app.system === "app") return "systemApp";
  if (app.runtime === "container" || app.lifecycle === "always-on") return "server";
  if (app.runtime === "upstream") return "linuxRuntime";
  return "native";
}
