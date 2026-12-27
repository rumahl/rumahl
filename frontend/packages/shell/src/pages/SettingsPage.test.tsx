import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { App } from "../App";
import { demoSnapshot } from "../demo/snapshot";
import { DemoBackend } from "../demo/backend";
import { versionLabel } from "../system-labels";

test("marks the native Pets app as AI-created in its details", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/apps/system/pets" />);
  expect(await screen.findByRole("heading", { level: 1, name: "Pets" })).toBeInTheDocument();
  expect(screen.getByText("Created entirely with AI")).toBeInTheDocument();
});

test("settings overview keeps existing routes and the active navigation state", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings" />);
  expect(await screen.findByText("Make this desktop your own.")).toBeInTheDocument();
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  const display = within(navigation).getByRole("link", { name: "Personalization" });
  fireEvent.click(display);
  await waitFor(() => expect(display).toHaveAttribute("aria-current", "page"));
  expect(await screen.findByRole("heading", { name: "Personalization" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("link", { name: /Surface effects/ }));
  expect(await screen.findByRole("heading", { level: 1, name: "Surface effects" })).toBeInTheDocument();
  expect(await screen.findByRole("switch", { name: "Transparency effects" })).toBeInTheDocument();
  expect(within(navigation).queryByRole("link", { name: "Workspace" })).toBeNull();
  const accessibility = within(navigation).getByRole("link", { name: "Accessibility" });
  fireEvent.click(accessibility);
  await waitFor(() => expect(accessibility).toHaveAttribute("aria-current", "page"));
  expect(await screen.findByRole("switch", { name: "Still backgrounds" })).toBeInTheDocument();
});

test("personalization overview links every section page", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display" />);
  expect(await screen.findByRole("heading", { name: "Personalization" })).toBeInTheDocument();
  for (const [name, href] of [
    ["Appearance", "/settings/display/appearance"],
    ["Wallpaper", "/settings/display/wallpaper"],
    ["Window behaviour", "/settings/display/windows"],
    ["Typography", "/settings/display/typography"],
    ["Surface effects", "/settings/display/surface"],
    ["Manage themes", "/settings/display/themes"],
  ] as const) {
    expect(document.querySelector<HTMLAnchorElement>(`a[href="${href}"]`)).toHaveTextContent(name);
  }
  expect(document.querySelector('a[href="/settings/display/advanced"]')).toBeNull();
});

test("personalization subpage keeps the back button and section content", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/typography" />);
  expect(await screen.findByRole("heading", { name: "Typography" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Back" })).toHaveAttribute("href", "/settings/display");
  expect(screen.getByText("Text size")).toBeInTheDocument();
  expect(screen.queryByRole("switch", { name: "Transparency effects" })).toBeNull();
});

test("profile shortcut opens the account settings", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/" />);
  fireEvent.click(await screen.findByLabelText("Open account menu"));
  fireEvent.click(await screen.findByRole("menuitem", { name: "Account" }));
  expect(await screen.findByRole("heading", { name: "Account" })).toBeInTheDocument();
  const settings = screen.getByRole("region", { name: "Settings" });
  const avatars = within(settings).getAllByRole("button", { name: "Open account menu" });
  expect(avatars).toHaveLength(2);
  for (const avatar of avatars) {
    fireEvent.click(avatar);
    expect(screen.getByRole("menuitem", { name: "Switch user" })).toBeVisible();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(avatar).toHaveFocus();
  }
  expect(screen.getAllByText("Kaim").length).toBeGreaterThan(0);
  expect(screen.getByRole("link", { name: "Back" })).toHaveAttribute("href", "/settings");
  expect(screen.getByRole("button", { name: "Sign out" })).toBeInTheDocument();
});

test("both account avatars open the editor and saved changes reach the shell", async () => {
  const backend = new DemoBackend();
  render(<App snapshot={demoSnapshot} live={{ request: backend.request, openEvents: backend.openEvents,
    demo: { frameOrigin: location.origin } }} initialLocation="/settings/account" />);
  const edit = await screen.findByRole("button", { name: "Edit profile" });
  await waitFor(() => expect(edit).toBeEnabled());
  const settings = screen.getByRole("region", { name: "Settings" });
  for (const avatar of within(settings).getAllByRole("button", { name: "Open account menu" })) {
    fireEvent.click(avatar);
    fireEvent.click(screen.getByRole("menuitem", { name: "Change picture" }));
    const form = screen.getByRole("dialog", { name: "Change picture" });
    expect(await within(form).findByRole("button", { name: "Pictures/" })).toBeVisible();
    expect(within(form).getByRole("button", { name: "Upload" })).toBeEnabled();
    fireEvent.click(within(form).getByText("Cancel"));
    expect(avatar).toHaveFocus();
  }
  fireEvent.click(edit);
  const name = screen.getByRole("textbox", { name: "Display name" });
  expect(name).toHaveValue("Kaim");
  fireEvent.change(name, { target: { value: "   " } });
  const save = screen.getByRole("button", { name: "Save" });
  expect(save).toBeDisabled();
  fireEvent.change(name, { target: { value: "  Mira  " } });
  fireEvent.click(save);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Edit profile" })).toBeNull());
  expect(within(settings).getAllByText("Mira")).toHaveLength(2);
  expect(document.querySelector<HTMLImageElement>(".menubar__user img")?.src).toMatch(/^data:image\/svg\+xml/);
  expect(await (await new DemoBackend().request("/api/v1/shell/profile")).json()).toMatchObject({ displayName: "Mira" });
});

test("administration navigation is only shown to administrators", async () => {
  const owner = render(<App snapshot={demoSnapshot} initialLocation="/settings" />);
  expect(await screen.findByRole("link", { name: "Users" })).toBeInTheDocument();
  owner.unmount();
  render(<App snapshot={{ ...demoSnapshot, user: { ...demoSnapshot.user, role: "user" } }} initialLocation="/settings" />);
  await screen.findByText("Make this desktop your own.");
  expect(screen.queryByRole("link", { name: "Users" })).toBeNull();
});

test("administrator user management loads accounts", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
    users: [{ id: "20000000-0000-4000-8000-000000000001", username: "ada", displayName: "Ada Example", status: "active", role: "administrator" }]
  }), { status: 200, headers: { "Content-Type": "application/json" } })));
  try {
    render(<App snapshot={demoSnapshot} initialLocation="/settings/admin/users" />);
    expect(await screen.findByRole("heading", { name: "Users" })).toBeInTheDocument();
    expect(await screen.findByText("Ada Example")).toBeInTheDocument();
    expect(screen.getByText(/@ada/)).toBeInTheDocument();
  } finally {
    vi.unstubAllGlobals();
  }
});

test("overview search links to subpages and never reveals administrator links to regular users", async () => {
  render(<App snapshot={{ ...demoSnapshot, user: { ...demoSnapshot.user, role: "user" } }} initialLocation="/settings" />);
  const search = await screen.findByRole("searchbox", { name: "Search settings" });
  fireEvent.change(search, { target: { value: "tyPoGraPhy" } });
  expect(screen.getByRole("link", { name: /Typography/ })).toHaveAttribute("href", "/settings/display/typography");
  fireEvent.change(search, { target: { value: "Users" } });
  expect(document.querySelector('a[href="/settings/admin/users"]')).toBeNull();
  fireEvent.change(search, { target: { value: "zzz-unknown" } });
  expect(screen.getByText("No matching settings.")).toBeInTheDocument();
  fireEvent.keyDown(search, { key: "Escape" });
  expect(search).toHaveValue("");
});

test("selecting a user opens a focused account detail view", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({
    users: [{ id: "20000000-0000-4000-8000-000000000001", username: "ada", displayName: "Ada Example", status: "active", role: "administrator" }]
  }), { status: 200, headers: { "Content-Type": "application/json" } })));
  try {
    render(<App snapshot={demoSnapshot} initialLocation="/settings/admin/users/20000000-0000-4000-8000-000000000001" />);
    expect(await screen.findByRole("heading", { level: 1, name: "Ada Example" })).toBeInTheDocument();
    expect(screen.getByText("Name and username")).toBeInTheDocument();
    expect(screen.getByText("Account type")).toBeInTheDocument();
    expect(screen.getByText("Account enabled")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reset password" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove user" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Manage sessions" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Back" })).toHaveAttribute("href", "/settings/admin/users");
    const breadcrumb = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(breadcrumb).getByRole("link", { name: "Users" })).toHaveAttribute("href", "/settings/admin/users");
    expect(breadcrumb).toHaveTextContent("Ada Example");
  } finally {
    vi.unstubAllGlobals();
  }
});

test("settings pages expose their nesting as a breadcrumb", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display/surface" />);
  const breadcrumb = await screen.findByRole("navigation", { name: "Breadcrumb" });
  expect(within(breadcrumb).getByRole("link", { name: "Overview" })).toHaveAttribute("href", "/settings");
  expect(within(breadcrumb).getByRole("link", { name: "Personalization" })).toHaveAttribute("href", "/settings/display");
  expect(breadcrumb).toHaveTextContent("Surface effects");
});

test("resizes the settings navigation with the inner separator", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/display" />);
  const separator = await screen.findByRole("separator", { name: "Resize settings navigation" });
  fireEvent.keyDown(separator, { key: "ArrowRight" });
  await waitFor(() => expect(separator).toHaveAttribute("aria-valuenow", "150"));
  expect(localStorage.getItem("rumahl.settings.sidenav-width")).toBe("150");
});

test("apps settings lists installed apps for management", async () => {
  render(<App snapshot={{ ...demoSnapshot, apps: [{ id: "com.example.notes", title: "Notes", launchable: true }] }} initialLocation="/settings/apps" />);
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Apps" })).toHaveAttribute("aria-current", "page");
  const notes = await waitFor(() => document.querySelector<HTMLAnchorElement>('.settings-content a[href="/settings/apps/com.example.notes"]'));
  expect(notes).toHaveTextContent("Notes");
  expect(document.querySelector('.settings-content a[href="/settings/store"]')).toBeNull();
});

test("app management opens without an app-specific settings link", async () => {
  render(<App snapshot={{ ...demoSnapshot, apps: [{ id: "com.example.notes", title: "Notes", launchable: true }] }} initialLocation="/settings/apps/com.example.notes" />);
  expect(await screen.findByRole("heading", { name: "Notes" })).toBeInTheDocument();
  expect(screen.queryByRole("link", { name: /App settings/ })).toBeNull();
});

test("system exposes hardware, network, storage, system and client under the sidebar", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/system" />);
  expect(await screen.findByRole("heading", { name: "System" })).toBeInTheDocument();
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  for (const [name, href] of [
    ["Hardware", "/settings/system/hardware"],
    ["Network", "/settings/system/network"],
    ["Storage", "/settings/system/storage"],
    ["System", "/settings/system"],
    ["Client", "/settings/system/client"]
  ] as const) {
    expect(within(navigation).getByRole("link", { name })).toHaveAttribute("href", href);
  }
  expect(within(navigation).getByRole("link", { name: "System" })).toHaveAttribute("aria-current", "page");
  expect(document.querySelector('a[href="/settings/system/device"]')).toBeNull();
  expect(document.querySelector('a[href="/settings/system/version"]')).toBeNull();
  expect(screen.queryByText("Frontend version")).toBeNull();
  expect(screen.getAllByText("Version").length).toBeGreaterThan(0);
  expect(screen.getByText(versionLabel(false))).toBeInTheDocument();
});

test("the retired version route lands on System", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/system/version" />);
  expect(await screen.findByRole("heading", { name: "System" })).toBeInTheDocument();
  expect(screen.queryByText("Frontend version")).toBeNull();
  expect(screen.getAllByText("Version").length).toBeGreaterThan(0);
});

test("device settings land in the client area and show honest unavailable-worker state", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/system/device" />);
  expect(await screen.findByRole("heading", { name: "Client" })).toBeInTheDocument();
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Client" })).toHaveAttribute("aria-current", "page");
  expect(screen.getByText("Secure connection required")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Retry registration" })).toBeDisabled();
  expect(screen.getByText(/private files and apps still require the server/)).toBeInTheDocument();
});


test("supported browser without a registration is not reported as active", async () => {
  vi.stubGlobal("isSecureContext", true);
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: {
    controller: null, getRegistration: async () => undefined,
    addEventListener: vi.fn(), removeEventListener: vi.fn()
  } });
  const view = render(<App snapshot={demoSnapshot} initialLocation="/settings/system/device" />);
  try {
    expect(await screen.findByText("Not registered")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Retry registration" })).toBeEnabled();
    expect(screen.queryByText("Active · controls this window")).not.toBeInTheDocument();
  } finally {
    view.unmount();
    Reflect.deleteProperty(navigator, "serviceWorker");
    vi.unstubAllGlobals();
  }
});

test("accessibility controls affect the shell and the skip button moves focus to settings content", async () => {
  render(<App snapshot={demoSnapshot} initialLocation="/settings/accessibility" />);
  expect(await screen.findByRole("heading", { name: "Accessibility", level: 1 })).toBeInTheDocument();
  const skip = screen.getByRole("button", { name: "Skip settings navigation" });
  skip.focus();
  fireEvent.click(skip);
  expect(screen.getByRole("region", { name: "Settings content" })).toHaveFocus();

  for (const [label, className] of [
    ["Stronger focus outline", "accessibility-strong-focus"],
    ["Underline links", "accessibility-underline-links"],
    ["Stronger secondary text", "accessibility-strong-text"]
  ] as const) {
    const control = screen.getByRole("switch", { name: label });
    expect(control).not.toBeChecked();
    fireEvent.click(control);
    expect(control).toBeChecked();
    expect(document.body).toHaveClass(className);
    fireEvent.click(control);
    expect(document.body).not.toHaveClass(className);
  }
  expect(screen.getByRole("slider", { name: "Text size" })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "Reduce motion" })).toBeInTheDocument();
  expect(screen.getByRole("switch", { name: "Still backgrounds" })).toBeInTheDocument();
});
