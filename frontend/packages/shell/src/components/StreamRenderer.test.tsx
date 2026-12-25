import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { StreamRenderer } from "./StreamRenderer";
import { grantStreamSession } from "../stream-client";
import type * as StreamClient from "../stream-client";
import type * as StreamTransport from "./stream-transport";
import { clearOsDrag, writeOsDrag } from "../shell/os-drag";

vi.mock("../stream-client", async importOriginal => ({
  ...await importOriginal<typeof StreamClient>(),
  grantStreamSession: vi.fn(async () => "/api/v1/shell/streams/session/index.html")
}));
vi.mock("./stream-transport", async importOriginal => ({
  ...await importOriginal<typeof StreamTransport>(),
  chooseStreamTransport: async () => "websockets",
  applyStreamTransport: vi.fn()
}));

test("focusing a connecting secondary display keeps its first iframe", async () => {
  const request = vi.fn<typeof fetch>();
  const firstRender = render(<StreamRenderer id="secondary-test" title="Secondary" request={request} display={1} />);
  const frame = await screen.findByTitle("Secondary");
  expect(frame.getAttribute("src")).toContain("#display2");

  fireEvent.focus(window);
  firstRender.rerender(<StreamRenderer id="secondary-test" title="Secondary" request={vi.fn<typeof fetch>()} display={1} />);

  await waitFor(() => {
    expect(screen.getByTitle("Secondary")).toBe(frame);
    expect(grantStreamSession).toHaveBeenCalledTimes(1);
  });
});


test("forwards a streamed drag gesture and only opens the selection when accepted", async () => {
  const calls: Array<{ url: string; phase?: string; token?: string }> = [];
  const request = vi.fn<typeof fetch>(async (input, init) => {
    const url = String(input);
    if (url.endsWith("/drag")) {
      const body = JSON.parse(String(init?.body ?? "{}")) as { phase?: string; token?: string };
      calls.push({ url, ...body });
      if (body.phase === "start") return Response.json({ token: "a".repeat(32) });
      if (body.phase === "move") return Response.json({ accepted: true, action: "copy", pending: true });
      if (body.phase === "drop") return Response.json({ accepted: true, action: "copy" });
      return Response.json({ ok: true });
    }
    return Response.json({ windows: [], intents: [], events: [] });
  });
  const id = "4485f47e-a1cd-4b7b-a7c2-203086be13f5";
  render(<StreamRenderer id={id} title="Chrome" request={request} />);
  const frame = await screen.findByTitle("Chrome");
  const surface = document.querySelector<HTMLElement>(".stream-surface")!;
  frame.getBoundingClientRect = () => ({ left: 0, top: 0, right: 1000, bottom: 600, width: 1000, height: 600, x: 0, y: 0, toJSON() { return {}; } });
  const item = { kind: "file" as const, id: "file-1", name: "notes.txt", directory: false };
  const transfer = {
    types: ["application/x-rumahl-file"],
    effectAllowed: "copyMove",
    dropEffect: "none",
    setData() {},
    getData() { return JSON.stringify(item); },
  } as unknown as DataTransfer;
  writeOsDrag(transfer, item);

  fireEvent.dragOver(surface, { dataTransfer: transfer, clientX: 500, clientY: 300 });
  await waitFor(() => expect(calls.some(call => call.phase === "start")).toBe(true));
  await act(async () => { await Promise.resolve(); });
  await waitFor(() => expect(transfer.dropEffect).toBe("copy"));
  fireEvent.drop(surface, { dataTransfer: transfer, clientX: 500, clientY: 300 });
  await waitFor(() => expect(calls.some(call => call.phase === "drop")).toBe(true));
  const drop = calls.find(call => call.phase === "drop")!;
  expect(drop.token).toBe("a".repeat(32));
  clearOsDrag();
});
