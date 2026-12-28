import { startShell } from "../runtime";
import { setStoreImageDemoMode } from "../store/sources";
import { DemoBackend } from "./backend";
import { seedDemoStoreSource } from "./seed-store";
import { seedDemoThemes } from "./seed-themes";

declare const __RUMAHL_DEMO_WIDGET_ORIGIN__: string;

// Seed the demo's installed theme and official Store source before the shell
// resolves the first paint.
seedDemoThemes();
seedDemoStoreSource();
setStoreImageDemoMode(true);

const widgetOrigin = __RUMAHL_DEMO_WIDGET_ORIGIN__ || window.location.origin;
const backend = new DemoBackend({ widgetOrigin });

await startShell({
  request: backend.request,
  openEvents: backend.openEvents,
  allowDevelopmentLoopback: true,
  demo: { frameOrigin: widgetOrigin },
  renderFailure: () => {
    const root = document.getElementById("root");
    if (!root) return;
    root.replaceChildren();
    const message = document.createElement("p");
    message.className = "startup-message startup-message--error";
    message.textContent = "The demo could not start. Reload the page to try again.";
    root.append(message);
  }
});
