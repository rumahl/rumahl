import { resolveFileOpen } from "./openFile";
import { beforeEach, expect, test } from "vitest";
import {
  clearFileAssociation,
  extensionOf,
  fileAssociation,
  handlerById,
  resetFileAssociations,
  setFileAssociation
} from "./fileTypes";

beforeEach(() => resetFileAssociations());

test("extracts the lowercase extension of a name", () => {
  expect(extensionOf("Notes.TXT")).toBe("txt");
  expect(extensionOf("archive.tar.gz")).toBe("gz");
  expect(extensionOf("photo.jpeg")).toBe("jpeg");
  expect(extensionOf("README")).toBe("");
  expect(extensionOf(".gitignore")).toBe("");
  expect(extensionOf("trailing.")).toBe("");
});

test("associates a file with a program by extension", () => {
  expect(fileAssociation("notes.txt")?.id).toBe("text");
  expect(fileAssociation("photo.PNG")?.id).toBe("image");
  expect(fileAssociation("clip.mp4")?.id).toBe("media");
  expect(fileAssociation("manual.pdf")?.id).toBe("pdf");
  expect(fileAssociation("notes.txt")?.installed).toBe(true);
  expect(fileAssociation("notes.txt")?.appPath).toBe("/app/editor");
  expect(fileAssociation("README.md")?.id).toBe("text");
  expect(fileAssociation("config.yaml")?.id).toBe("text");
  expect(fileAssociation("main.tsx")?.id).toBe("text");
  expect(fileAssociation("Makefile")?.id).toBe("text");
  expect(fileAssociation(".gitignore")?.id).toBe("text");
  expect(fileAssociation(".env")?.id).toBe("text");
  expect(fileAssociation("unknown.xyz")).toBeUndefined();
});

test("a program can be swapped per extension and reset", () => {
  setFileAssociation("txt", "image");
  expect(fileAssociation("notes.txt")?.id).toBe("image");
  clearFileAssociation("txt");
  expect(fileAssociation("notes.txt")?.id).toBe("text");
});

test("ignores unknown handlers", () => {
  setFileAssociation("txt", "does-not-exist");
  expect(fileAssociation("notes.txt")?.id).toBe("text");
});

test("resolves personal and host files as data on the registered app route", () => {
  const name = "Einkauf & Ideen #1.TXT";
  const personal = resolveFileOpen({ name, id: "doc-1" });
  expect(personal).toEqual({ program: "text", path: "/app/editor?name=Einkauf+%26+Ideen+%231.TXT&id=doc-1" });
  const host = resolveFileOpen({ name, area: "system", path: "config/" + name });
  expect(host).toEqual({ program: "text", path: "/app/editor?name=Einkauf+%26+Ideen+%231.TXT&source=host&area=system&path=config%2FEinkauf+%26+Ideen+%231.TXT" });
});

test("opens with an explicitly chosen program even without a registered association", () => {
  const selected = handlerById("text")!;
  expect(resolveFileOpen({ name: "mystery.xyz", id: "doc-2" }, [], selected)).toEqual({
    program: "text", path: "/app/editor?name=mystery.xyz&id=doc-2"
  });
});

test("respects overrides, unavailable programs and disabled apps without fallback downloads", () => {
  const doc = { name: "notes.txt", id: "demo" };
  expect(resolveFileOpen(doc, ["editor"])).toHaveProperty("error.program", "Text editor");
  setFileAssociation("txt", "image");
  expect(resolveFileOpen(doc)).toHaveProperty("error.program");
  expect(resolveFileOpen({ ...doc, name: "unknown.xyz" })).toEqual({ error: { name: "unknown.xyz", extension: "xyz" } });
});
