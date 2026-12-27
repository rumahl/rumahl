#!/usr/bin/env node
/**
 * Regenerates the static picker thumbnails for the Pets studio.
 *
 * The studio loads pre-rendered images instead of drawing a live companion per
 * option. Run a dev server first (the normal `pnpm dev:demo` on :5190) and then:
 *
 *   node scripts/generate-pet-previews.mjs
 *
 * Set PET_PREVIEW_URL to point at another server and CHROME_BIN to another
 * Chromium build. Good-looking output only needs Canvas 2D, so WebGL is off and
 * reduced motion keeps every shot in the same neutral pose.
 */
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const outDir = resolve(here, "../src/apps/pets/previews");
const url = process.env.PET_PREVIEW_URL ?? "http://127.0.0.1:5190/pet-previews.html";
const chromeBin = process.env.CHROME_BIN ?? "google-chrome";
const port = 9361 + Math.floor(Math.random() * 200);
const profile = `/dev/shm/rumahl-pet-previews-${Date.now()}`;

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

const chrome = spawn(
  chromeBin,
  [
    "--headless=new",
    "--disable-gpu",
    "--disable-webgl",
    "--disable-3d-apis",
    "--no-sandbox",
    "--hide-scrollbars",
    `--user-data-dir=${profile}`,
    `--remote-debugging-port=${port}`,
    "about:blank"
  ],
  { stdio: "ignore" }
);

let socket;
try {
  let target;
  for (let attempt = 0; attempt < 100; attempt += 1) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
      target = list.find((entry) => entry.type === "page");
      if (target) break;
    } catch {
      // Chrome is still starting.
    }
    await wait(200);
  }
  if (!target) throw new Error("Chrome did not expose a debugging target");

  socket = new WebSocket(target.webSocketDebuggerUrl);
  let sequence = 0;
  const pending = new Map();
  const send = (method, params = {}) =>
    new Promise((accept, reject) => {
      const id = (sequence += 1);
      pending.set(id, { accept, reject });
      socket.send(JSON.stringify({ id, method, params }));
    });
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    const handler = pending.get(message.id);
    if (!handler) return;
    pending.delete(message.id);
    if (message.error) handler.reject(new Error(message.error.message));
    else handler.accept(message.result);
  });
  await new Promise((accept) => socket.addEventListener("open", accept, { once: true }));

  const evaluate = (expression, awaitPromise = false) =>
    send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise }).then((result) => {
      if (result.exceptionDetails) {
        throw new Error(result.exceptionDetails.exception?.description ?? "Evaluation failed");
      }
      return result.result.value;
    });

  await send("Page.enable");
  await send("Runtime.enable");
  await send("Emulation.setDeviceMetricsOverride", {
    width: 800,
    height: 600,
    deviceScaleFactor: 2,
    mobile: false
  });
  await send("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-reduced-motion", value: "reduce" }]
  });
  await send("Page.navigate", { url });

  for (let attempt = 0; attempt < 100; attempt += 1) {
    const ready = await evaluate(
      "typeof window.renderPetPreview === 'function' && Array.isArray(window.petPreviewJobs)"
    );
    if (ready) break;
    await wait(200);
  }

  const jobs = await evaluate("window.petPreviewJobs");
  if (!Array.isArray(jobs) || jobs.length === 0) {
    throw new Error(`No preview jobs on ${url}`);
  }

  mkdirSync(outDir, { recursive: true });
  let total = 0;
  for (const job of jobs) {
    const dataUrl = await evaluate(
      `window.renderPetPreview(${JSON.stringify(job.pet)})`,
      true
    );
    const base64 = String(dataUrl).replace(/^data:image\/png;base64,/, "");
    const file = join(outDir, job.file);
    writeFileSync(file, Buffer.from(base64, "base64"));
    total += base64.length;
    console.log(`[pets] ${job.file}`);
  }

  const size = await evaluate("document.querySelector('canvas').width");
  console.log(`[pets] wrote ${jobs.length} images at ${size}px into ${outDir}`);
  console.log(`[pets] base64 payload ${(total / 1024).toFixed(0)} KiB`);
} finally {
  socket?.close();
  chrome.kill("SIGTERM");
}
