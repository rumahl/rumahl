import { act, fireEvent, render, renderHook, waitFor } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import {
  AccountContext,
  ProfileImage,
  useAccountProfile,
  validProfile,
  type ProfileData
} from "./AccountProfile";
import type { ShellLiveSource } from "../live-updates";

const endpoint = "/api/v1/shell/profile";
const profile: ProfileData = {
  ownerId: "user-1",
  displayName: "Ada",
  locale: "en-US",
  avatar: ""
};

function live(request: ReturnType<typeof vi.fn>): ShellLiveSource {
  return { request } as unknown as ShellLiveSource;
}

test("validProfile accepts typed profiles and rejects unsafe presentation data", () => {
  expect(validProfile(profile)).toBe(true);
  expect(validProfile({ ...profile, avatar: "iVBORw0KGgoA" })).toBe(true);
  for (const value of [
    null,
    {},
    { ...profile, ownerId: "" },
    { ...profile, displayName: "" },
    { ...profile, displayName: "   " },
    { ...profile, displayName: "x".repeat(129) },
    { ...profile, displayName: "bad\nname" },
    { ...profile, displayName: "bad\u0085name" },
    { ...profile, locale: "fr-FR" },
    { ...profile, avatar: "https://example.org/a.png" },
    { ...profile, avatar: "iVBORw0KGgo" },
    { ...profile, avatar: "x".repeat(131073) }
  ]) {
    expect(validProfile(value)).toBe(false);
  }
});

test("loads a profile, fills a missing locale from the shell and closes the editor", async () => {
  const request = vi.fn(async () => Response.json({ ...profile, locale: null }));
  const source = live(request);
  const { result } = renderHook(() => useAccountProfile(source, "de-DE"));

  await waitFor(() => expect(result.current.profile?.locale).toBe("de-DE"));
  expect(request).toHaveBeenCalledWith(endpoint, expect.objectContaining({ cache: "no-store" }));
  expect(result.current.canEdit).toBe(true);

  act(() => result.current.edit());
  expect(result.current.editing).toBe("profile");
  act(() => result.current.close());
  expect(result.current.editing).toBeNull();
});

test("a malformed response fails closed and retry requests it again", async () => {
  const request = vi.fn()
    .mockResolvedValueOnce(Response.json({ ...profile, ownerId: "" }))
    .mockResolvedValueOnce(Response.json(profile));
  const source = live(request);
  const { result } = renderHook(() => useAccountProfile(source, "en-US"));

  await waitFor(() => expect(result.current.failed).toBe(true));
  expect(result.current.profile).toBeNull();
  expect(result.current.canEdit).toBe(false);

  act(() => result.current.retry());
  await waitFor(() => expect(result.current.profile?.displayName).toBe("Ada"));
  expect(result.current.failed).toBe(false);
  expect(request).toHaveBeenCalledTimes(2);
});

test("saving only sends a valid profile for the same account", async () => {
  const request = vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === "PUT" ? new Response(null, { status: 204 }) : Response.json(profile));
  const source = live(request);
  const { result } = renderHook(() => useAccountProfile(source, "en-US"));
  await waitFor(() => expect(result.current.profile?.ownerId).toBe("user-1"));
  request.mockClear();

  await act(async () => {
    await expect(result.current.save({ ...profile, ownerId: "other" })).rejects.toThrow();
    await expect(result.current.save({ ...profile, displayName: " " })).rejects.toThrow();
  });
  expect(request).not.toHaveBeenCalled();

  const next = { ...profile, displayName: "Grace", locale: "de-DE" };
  await act(async () => { await result.current.save(next); });
  expect(request).toHaveBeenCalledWith(endpoint, expect.objectContaining({
    method: "PUT",
    body: JSON.stringify(next)
  }));
  expect(result.current.profile).toEqual(next);
  expect(result.current.editing).toBeNull();
});

test("a rejected save keeps the previously loaded profile", async () => {
  const request = vi.fn(async (_url: string, init?: RequestInit) =>
    init?.method === "PUT" ? new Response(null, { status: 503 }) : Response.json(profile));
  const source = live(request);
  const { result } = renderHook(() => useAccountProfile(source, "en-US"));
  await waitFor(() => expect(result.current.profile).not.toBeNull());

  await act(async () => {
    await expect(result.current.save({ ...profile, displayName: "Grace" })).rejects.toThrow();
  });
  expect(result.current.profile).toEqual(profile);
});

test("the account picture uses the avatar and falls back to the default avatar", () => {
  const account = { profile: { ...profile, avatar: "iVBORw0KGgoA" } } as unknown as ReturnType<typeof useAccountProfile>;
  const view = render(<AccountContext value={account}><ProfileImage /></AccountContext>);
  const image = view.container.querySelector("img");
  expect(image).toHaveAttribute("src", "data:image/png;base64,iVBORw0KGgoA");

  fireEvent.error(image!);
  const fallback = view.container.querySelector("img");
  expect(fallback).not.toBeNull();
  expect(fallback).not.toBe(image);
  expect(fallback!.getAttribute("src")).toContain("data:image/svg+xml");
  view.unmount();

  const empty = render(<ProfileImage />);
  expect(empty.container.querySelector("img")!.getAttribute("src")).toContain("data:image/svg+xml");
});
