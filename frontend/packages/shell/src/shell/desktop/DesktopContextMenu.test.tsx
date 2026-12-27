import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { I18nProvider } from "../../i18n";
import type { ShellApp } from "../../apps/useShellApps";
import { DesktopContextMenu, type DesktopContextMenuProps } from "./DesktopContextMenu";

const serverApp: ShellApp = {
  id: "io.example.server",
  title: "Server",
  path: "/app/io.example.server",
  launchable: true,
  system: false,
  kind: "app",
  runtime: "container",
  installationId: "01990000-0000-7000-8000-000000000999"
};

function props(status: "running" | "stopped"): DesktopContextMenuProps {
  return {
    menu: { x: 20, y: 20, appId: serverApp.id },
    app: serverApp,
    appStatus: status,
    hidden: [],
    widgets: true,
    onClose: vi.fn(),
    onOpenFile: vi.fn(),
    onOpen: vi.fn(),
    onStartApp: vi.fn(),
    onStopApp: vi.fn(),
    onRestartApp: vi.fn(),
    onOpenAppSettings: vi.fn(),
    onRemove: vi.fn(),
    onRestoreApp: vi.fn(),
    onSave: vi.fn(),
    onRestoreLayout: vi.fn(),
    onShowDesktop: vi.fn(),
    onResetLayout: vi.fn(),
    onToggleWidgets: vi.fn(),
    onOpenSettings: vi.fn()
  };
}

test("server app menu shows a green running indicator with a stop action", () => {
  const value = props("running");
  render(<I18nProvider locale="en"><DesktopContextMenu {...value} /></I18nProvider>);
  const menu = screen.getByRole("menu", { name: "Desktop menu" });
  expect(menu.querySelector(".desktop-menu__server")).toHaveAttribute("data-running", "true");
  expect(screen.getByText("Running")).toBeInTheDocument();
  const stop = screen.getByRole("menuitem", { name: "Stop" });
  fireEvent.click(stop);
  expect(value.onStopApp).toHaveBeenCalledOnce();
});

test("stopped server app offers a start action instead", () => {
  const value = props("stopped");
  render(<I18nProvider locale="en"><DesktopContextMenu {...value} /></I18nProvider>);
  expect(screen.getByText("Stopped")).toBeInTheDocument();
  expect(document.querySelector(".desktop-menu__server")).not.toHaveAttribute("data-running");
  const start = screen.getByRole("menuitem", { name: "Start" });
  fireEvent.click(start);
  expect(value.onStartApp).toHaveBeenCalledOnce();
});
