import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, test } from "vitest";
import { App } from "../App";
import { DemoBackend } from "../demo/backend";
import { demoSnapshot } from "../demo/snapshot";

function renderAt(location: string) {
  const backend = new DemoBackend();
  return render(<App snapshot={demoSnapshot} live={{
    request: backend.request,
    openEvents: backend.openEvents,
    demo: { frameOrigin: window.location.origin }
  }} initialLocation={location} />);
}

test("hardware page shows attached server devices and processor resources", async () => {
  renderAt("/settings/system/hardware");
  expect(await screen.findByRole("heading", { name: "Hardware" })).toBeInTheDocument();
  expect(await screen.findByText("Demo SSD 512 GB")).toBeInTheDocument();
  expect(screen.getByText("rumahl Demo Processor (8 cores)")).toBeInTheDocument();
  expect(screen.getByText("Attached devices")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Processor and resources" })).toBeInTheDocument();
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Hardware" })).toHaveAttribute("aria-current", "page");
});

test("network page has adapters, connection details and a real connectivity test", async () => {
  renderAt("/settings/system/network");
  expect(await screen.findByRole("heading", { name: "Network" })).toBeInTheDocument();
  await screen.findByText("fe80::200:ff:fe00:1/64");
  const adapter = document.querySelector(".network-adapter");
  expect(adapter).not.toBeNull();
  expect(adapter).toHaveTextContent("eth0");
  expect(adapter).toHaveTextContent("Ethernet");
  expect(adapter).toHaveTextContent("Connected");
  expect(adapter).toHaveTextContent("192.168.1.20/24");
  expect(adapter).toHaveTextContent("02:00:00:00:00:01");
  expect(adapter).toHaveTextContent("1,000 Mbit/s");
  expect(adapter).toHaveTextContent("Data received");
  expect(screen.getAllByText("192.168.1.20/24").length).toBeGreaterThan(0);
  expect(screen.getByText("home.arpa")).toBeInTheDocument();

  const wiredCard = document.querySelectorAll<HTMLElement>(".network-config-card")[0]!;
  fireEvent.click(within(wiredCard).getByRole("button", { name: "Manual / static" }));
  fireEvent.change(within(wiredCard).getByRole("textbox", { name: "eth0 IPv4 address" }), { target: { value: "192.168.1.80" } });
  fireEvent.change(within(wiredCard).getByRole("textbox", { name: "eth0 Subnet prefix" }), { target: { value: "24" } });
  fireEvent.change(within(wiredCard).getByRole("textbox", { name: "eth0 Default gateway" }), { target: { value: "192.168.1.1" } });
  fireEvent.change(within(wiredCard).getByRole("textbox", { name: "eth0 DNS servers" }), { target: { value: "1.1.1.1, 9.9.9.9" } });
  fireEvent.click(within(wiredCard).getByRole("button", { name: "Apply" }));
  expect(await within(wiredCard).findByText("Network settings saved.")).toBeInTheDocument();
  expect((await screen.findAllByText("192.168.1.80/24")).length).toBeGreaterThan(0);

  const wifiCard = document.querySelectorAll<HTMLElement>(".network-config-card")[1]!;
  fireEvent.change(within(wifiCard).getByRole("textbox", { name: "Network name (SSID)" }), { target: { value: "Office" } });
  fireEvent.change(within(wifiCard).getByLabelText("Password"), { target: { value: "longenoughpassword" } });
  fireEvent.click(within(wifiCard).getByRole("switch", { name: "Hidden network" }));
  fireEvent.click(within(wifiCard).getByRole("button", { name: "Apply" }));
  expect(await within(wifiCard).findByText("Wi-Fi network saved.")).toBeInTheDocument();
  const savedOffice = await screen.findByText("Office");
  expect(savedOffice.closest(".network-saved-wifi")).toHaveTextContent("Hidden");

  fireEvent.click(screen.getByRole("button", { name: "Test connectivity" }));
  expect(await screen.findByText("Internet")).toBeInTheDocument();
  expect(screen.getAllByText("Reachable")).toHaveLength(4);
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Network" })).toHaveAttribute("aria-current", "page");
});

test("storage page shows breakdown, volumes, personal files and app data", async () => {
  renderAt("/settings/system/storage");
  expect(await screen.findByRole("heading", { name: "Storage" })).toBeInTheDocument();
  expect(await screen.findByText("Demo SSD 512 GB")).toBeInTheDocument();
  expect(screen.getByText("Storage breakdown")).toBeInTheDocument();
  expect(screen.getByText("System and other")).toBeInTheDocument();
  expect(screen.getAllByText("Personal files").length).toBeGreaterThan(0);
  expect(screen.getByText("Notes")).toBeInTheDocument();
  expect(screen.getAllByText("Storage limit").length).toBeGreaterThan(0);
  expect(screen.getByRole("link", { name: "Open Files" })).toHaveAttribute("href", "/app/files");
  expect(screen.getAllByRole("link", { name: "Manage" }).some((link) => link.getAttribute("href") === "/settings/apps/com.example.notes")).toBe(true);
  expect(screen.getAllByText("System volume").length).toBeGreaterThan(0);
  expect(screen.getAllByRole("progressbar", { name: "Personal files" }).length).toBeGreaterThan(0);
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Storage" })).toHaveAttribute("aria-current", "page");
});

test("system overview links to the dedicated areas and client shows one shared version", async () => {
  const view = renderAt("/settings/system");
  expect(await screen.findByRole("heading", { name: "System" })).toBeInTheDocument();
  expect(await screen.findByText("6.12.0-rumahl-demo")).toBeInTheDocument();
  for (const href of ["/settings/system/hardware", "/settings/system/network", "/settings/system/storage", "/settings/system/client"]) {
    expect(document.querySelector(`.settings-content a[href="${href}"]`)).toBeInTheDocument();
  }
  expect(screen.getByText("DEMO-0.1.0")).toBeInTheDocument();
  view.unmount();

  renderAt("/settings/system/client");
  expect(await screen.findByRole("heading", { name: "Client" })).toBeInTheDocument();
  expect(await screen.findByText("DEMO-0.1.0")).toBeInTheDocument();
  expect(screen.getByText("Display device")).toBeInTheDocument();
  expect(screen.getByText("Display device")).toBeInTheDocument();
  expect(screen.queryByText("Frontend version")).toBeNull();
  const navigation = screen.getByRole("navigation", { name: "Settings" });
  expect(within(navigation).getByRole("link", { name: "Client" })).toHaveAttribute("aria-current", "page");
});
