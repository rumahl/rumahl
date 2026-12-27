"use client";

import { useEffect, useRef, useState } from "react";
import { PetFallback, type PetCanvasSize } from "./PetFallback";
import { usePrefersReducedMotion } from "../../shell/use-reduced-motion";
import type { PetConfig } from "./pet-model";

type Motion = { kind: string; nonce: number } | null;

interface RGB { r: number; g: number; b: number }

function parseColor(value: string, fallback: string): RGB {
  const input = value.trim() || fallback;
  const hex = /^#([0-9a-f]{6})$/i.exec(input);
  if (hex) {
    const number = Number.parseInt(hex[1]!, 16);
    return { r: (number >> 16) & 255, g: (number >> 8) & 255, b: number & 255 };
  }
  const rgb = /^rgba?\((\d+)[,\s]+(\d+)[,\s]+(\d+)/i.exec(input);
  if (rgb) return { r: Number(rgb[1]), g: Number(rgb[2]), b: Number(rgb[3]) };
  return parseColor(fallback, "#f3e3c8");
}

function toHsl({ r, g, b }: RGB): { h: number; s: number; l: number } {
  const red = r / 255;
  const green = g / 255;
  const blue = b / 255;
  const max = Math.max(red, green, blue);
  const min = Math.min(red, green, blue);
  const l = (max + min) / 2;
  if (max === min) return { h: 0, s: 0, l };
  const delta = max - min;
  const s = l > 0.5 ? delta / (2 - max - min) : delta / (max + min);
  let h: number;
  if (max === red) h = (green - blue) / delta + (green < blue ? 6 : 0);
  else if (max === green) h = (blue - red) / delta + 2;
  else h = (red - green) / delta + 4;
  return { h: h / 6, s, l };
}

function hsl(h: number, s: number, l: number): string {
  return `hsl(${(h * 360).toFixed(1)} ${(s * 100).toFixed(1)}% ${(l * 100).toFixed(1)}%)`;
}

function mix(a: RGB, b: RGB, amount: number): RGB {
  return {
    r: a.r + (b.r - a.r) * amount,
    g: a.g + (b.g - a.g) * amount,
    b: a.b + (b.b - a.b) * amount
  };
}

function css({ r, g, b }: RGB): string {
  return `rgb(${Math.round(r)} ${Math.round(g)} ${Math.round(b)})`;
}

function roundedPolygon(path: Path2D, points: readonly [number, number][], radius: number) {
  const count = points.length;
  for (let index = 0; index < count; index += 1) {
    const [x, y] = points[index]!;
    const [px, py] = points[(index - 1 + count) % count]!;
    const [nx, ny] = points[(index + 1) % count]!;
    const prevLength = Math.hypot(px - x, py - y) || 1;
    const nextLength = Math.hypot(nx - x, ny - y) || 1;
    const startX = x + ((px - x) / prevLength) * radius;
    const startY = y + ((py - y) / prevLength) * radius;
    const endX = x + ((nx - x) / nextLength) * radius;
    const endY = y + ((ny - y) / nextLength) * radius;
    if (index === 0) path.moveTo(startX, startY);
    else path.lineTo(startX, startY);
    path.quadraticCurveTo(x, y, endX, endY);
  }
  path.closePath();
}

function lobedPath(lobes: number, amplitude: number, rx = 42, ry = 40): Path2D {
  const path = new Path2D();
  const steps = 180;
  for (let index = 0; index <= steps; index += 1) {
    const angle = (index / steps) * Math.PI * 2;
    const radius = 1 + amplitude * Math.cos(lobes * angle);
    const x = 60 + Math.cos(angle) * rx * radius;
    const y = 60 + Math.sin(angle) * ry * radius;
    if (index === 0) path.moveTo(x, y);
    else path.lineTo(x, y);
  }
  path.closePath();
  return path;
}

function shapePath(shape: PetConfig["shape"]): Path2D {
  if (shape === "heart") {
    const path = new Path2D();
    path.moveTo(60, 102);
    path.bezierCurveTo(24, 78, 18, 40, 38, 32);
    path.bezierCurveTo(48, 28, 58, 35, 60, 44);
    path.bezierCurveTo(62, 35, 72, 28, 82, 32);
    path.bezierCurveTo(102, 40, 96, 78, 60, 102);
    path.closePath();
    return path;
  }
  if (shape === "triangle") {
    const path = new Path2D();
    roundedPolygon(path, [[60, 16], [104, 96], [16, 96]], 16);
    return path;
  }
  if (shape === "diamond") {
    const path = new Path2D();
    roundedPolygon(path, [[60, 14], [104, 60], [60, 106], [16, 60]], 14);
    return path;
  }
  if (shape === "capsule") {
    const path = new Path2D();
    path.ellipse(60, 60, 49, 31, 0, 0, Math.PI * 2);
    return path;
  }
  if (shape === "cloud") return lobedPath(6, 0.075);
  if (shape === "flower") return lobedPath(6, 0.14);
  if (shape === "scalloped") return lobedPath(12, 0.045);
  if (shape === "butterfly") return lobedPath(4, 0.14);
  if (shape === "frog") {
    const path = new Path2D();
    path.arc(60, 66, 38, 0, Math.PI * 2);
    path.moveTo(56, 30);
    path.arc(40, 30, 17, 0, Math.PI * 2);
    path.moveTo(96, 30);
    path.arc(80, 30, 17, 0, Math.PI * 2);
    return path;
  }
  if (shape === "dog") {
    // One continuous silhouette so the floppy ears merge into the head
    // without internal fill seams in the gradient or fur texture.
    const path = new Path2D();
    path.moveTo(60, 22);
    path.bezierCurveTo(79, 22, 92, 34, 93, 50);
    path.bezierCurveTo(108, 50, 114, 72, 106, 91);
    path.bezierCurveTo(102, 100, 92, 101, 87, 91);
    path.bezierCurveTo(85, 84, 85, 76, 84, 68);
    path.bezierCurveTo(85, 82, 75, 96, 60, 96);
    path.bezierCurveTo(45, 96, 35, 82, 36, 68);
    path.bezierCurveTo(35, 76, 35, 84, 33, 91);
    path.bezierCurveTo(28, 101, 18, 100, 14, 91);
    path.bezierCurveTo(6, 72, 12, 50, 27, 50);
    path.bezierCurveTo(28, 34, 41, 22, 60, 22);
    path.closePath();
    return path;
  }
  if (shape === "cat") {
    // One continuous head-and-ears silhouette avoids seams on the forehead.
    const path = new Path2D();
    path.moveTo(26, 13);
    path.quadraticCurveTo(22, 28, 25, 43);
    path.bezierCurveTo(15, 54, 15, 79, 31, 90);
    path.bezierCurveTo(41, 98, 79, 98, 89, 90);
    path.bezierCurveTo(105, 79, 105, 54, 95, 43);
    path.quadraticCurveTo(98, 28, 94, 13);
    path.quadraticCurveTo(90, 8, 83, 14);
    path.lineTo(69, 29);
    path.quadraticCurveTo(60, 24, 51, 29);
    path.lineTo(37, 14);
    path.quadraticCurveTo(30, 8, 26, 13);
    path.closePath();
    return path;
  }
  const path = new Path2D();
  path.arc(60, 60, 42, 0, Math.PI * 2);
  return path;
}

function eyePositions(pet: PetConfig): { left: [number, number]; right: [number, number] } {
  if (pet.shape === "frog") return { left: [40, 30], right: [80, 30] };
  if (pet.shape === "capsule") return { left: [46, 58], right: [74, 58] };
  return { left: [46, 56], right: [74, 56] };
}

function bowPosition(pet: PetConfig): number {
  if (pet.shape === "capsule") return 82;
  if (pet.shape === "triangle") return 88;
  if (pet.shape === "heart") return 90;
  if (pet.shape === "diamond") return 92;
  return 96;
}

/** Build dense felt/fiber patterns once per density; they are multiplied over the body. */
const fiberCanvases = new Map<string, HTMLCanvasElement>();

function fiberPattern(context: CanvasRenderingContext2D, density: PetConfig["furDensity"]): CanvasPattern | null {
  let canvas = fiberCanvases.get(density);
  if (!canvas) {
    canvas = document.createElement("canvas");
    canvas.width = canvas.height = 96;
    const fiber = canvas.getContext("2d");
    if (!fiber) return null;
    fiber.clearRect(0, 0, 96, 96);
    const count = density === "soft" ? 1200 : density === "shaggy" ? 3600 : 2200;
    for (let index = 0; index < count; index += 1) {
      const x = Math.random() * 96;
      const y = Math.random() * 96;
      const length = density === "shaggy" ? 4 + Math.random() * 9 : 2 + Math.random() * 6;
      const drift = (Math.random() - 0.5) * 3;
      const shade = 95 + Math.floor(Math.random() * 110);
      fiber.strokeStyle = `rgb(${shade} ${shade} ${shade} / ${(0.3 + Math.random() * 0.35).toFixed(2)})`;
      fiber.lineWidth = 0.35 + Math.random() * 0.5;
      fiber.beginPath();
      fiber.moveTo(x, y);
      fiber.lineTo(x + drift, y - length);
      fiber.stroke();
    }
    fiberCanvases.set(density, canvas);
  }
  return context.createPattern(canvas, "repeat");
}

function drawHeartEye(context: CanvasRenderingContext2D, x: number, y: number, scale = 1) {
  context.beginPath();
  context.moveTo(x, y + 6.4 * scale);
  context.bezierCurveTo(x - 9 * scale, y + 0.5 * scale, x - 7.5 * scale, y - 7.5 * scale, x - 3 * scale, y - 7.5 * scale);
  context.bezierCurveTo(x - 1.2 * scale, y - 7.5 * scale, x, y - 5.6 * scale, x, y - 3.8 * scale);
  context.bezierCurveTo(x, y - 5.6 * scale, x + 1.2 * scale, y - 7.5 * scale, x + 3 * scale, y - 7.5 * scale);
  context.bezierCurveTo(x + 7.5 * scale, y - 7.5 * scale, x + 9 * scale, y + 0.5 * scale, x, y + 6.4 * scale);
  context.closePath();
  context.fill();
}

function drawEyes(
  context: CanvasRenderingContext2D,
  pet: PetConfig,
  positions: { left: [number, number]; right: [number, number] },
  blink: number,
  winkSide: number | null,
  shiftX = 0,
  shiftY = 0
) {
  const ink = "#18161c";
  context.save();
  context.fillStyle = ink;
  context.strokeStyle = ink;
  context.lineWidth = 2.3;
  context.lineCap = "round";
  if (pet.shape === "frog") {
    for (const [index, [rawX, rawY]] of [positions.left, positions.right].entries()) {
      const x = rawX + shiftX;
      const y = rawY + shiftY;
      const squished = pet.face === "sleepy" || pet.face === "happy" || (pet.face === "wink" && index === 1) || (pet.face === "silly" && index === 1);
      context.fillStyle = "#f7f7f8";
      context.beginPath();
      context.ellipse(x, y, 10.5, 11.5, 0, 0, Math.PI * 2);
      context.fill();
      context.fillStyle = ink;
      if (pet.face === "love") {
        drawHeartEye(context, x, y + 1, 0.85);
      } else {
        const pupil = pet.face === "surprised" ? 1.18 : 1;
        context.beginPath();
        context.ellipse(x, y + 1, 5.6 * pupil, 6.4 * pupil * (squished ? 0.15 : 1) * blink, 0, 0, Math.PI * 2);
        context.fill();
      }
      context.fillStyle = "rgb(255 255 255 / .85)";
      context.beginPath();
      context.arc(x + 2, y - 2, 1.7, 0, Math.PI * 2);
      context.fill();
    }
    context.strokeStyle = ink;
    context.beginPath();
    context.arc(60, 80, 8, 0.1 * Math.PI, 0.9 * Math.PI);
    context.stroke();
    if (pet.face === "silly") {
      context.fillStyle = "#ff8fa3";
      context.beginPath();
      context.ellipse(60, 85, 3.4, 4.2, 0, 0, Math.PI * 2);
      context.fill();
    }
    context.restore();
    return;
  }
  for (const [index, [rawX, rawY]] of [positions.left, positions.right].entries()) {
    const x = rawX + shiftX;
    const y = rawY + shiftY;
    if (pet.face === "happy" || (pet.face === "wink" && index === 1)) {
      context.beginPath();
      context.arc(x, y + 1, 6.5, Math.PI * 1.1, Math.PI * 1.9);
      context.stroke();
      continue;
    }
    context.save();
    context.translate(x, y);
    context.fillStyle = ink;
    context.shadowColor = "rgb(0 0 0 / .28)";
    context.shadowBlur = 2.5;
    if (pet.face === "surprised") {
      context.fillStyle = "#f7f7f8";
      context.beginPath();
      context.ellipse(0, 0, 7.2, 8.4, 0, 0, Math.PI * 2);
      context.fill();
      context.fillStyle = ink;
      context.beginPath();
      context.ellipse(0, 1.2, 3.2, 4.2, 0, 0, Math.PI * 2);
      context.fill();
      context.restore();
      continue;
    }
    if (pet.face === "love") {
      drawHeartEye(context, 0, 0, 0.98);
      context.restore();
      continue;
    }
    if (pet.face === "grumpy" && index === 0) {
      context.strokeStyle = ink;
      context.lineWidth = 2.2;
      context.beginPath();
      context.moveTo(-6, -10.5);
      context.lineTo(6, -7.5);
      context.stroke();
    }
    if (pet.face === "grumpy" && index === 1) {
      context.strokeStyle = ink;
      context.lineWidth = 2.2;
      context.beginPath();
      context.moveTo(-6, -7.5);
      context.lineTo(6, -10.5);
      context.stroke();
    }
    if (pet.face === "silly" && index === 1) {
      context.beginPath();
      context.arc(0, 1, 6.5, Math.PI * 1.1, Math.PI * 1.9);
      context.stroke();
      context.restore();
      continue;
    }
    const flat = pet.face === "sleepy";
    context.beginPath();
    const eyeBlink = winkSide === null ? blink : (index === winkSide ? blink : 1);
    context.ellipse(0, pet.face === "grumpy" ? 1 : 0, pet.face === "grumpy" ? 4.7 : 5.2, (flat ? 1.2 : pet.face === "grumpy" ? 6.2 : 7.2) * eyeBlink, 0, 0, Math.PI * 2);
    context.fill();
    context.restore();
  }
  if (pet.face === "silly") {
    context.fillStyle = "#ff8fa3";
    context.beginPath();
    context.ellipse(60 + shiftX, 70 + shiftY, 3.6, 4.6, 0, 0, Math.PI * 2);
    context.fill();
    context.strokeStyle = ink;
    context.lineWidth = 2.1;
    context.beginPath();
    context.arc(60 + shiftX, 67 + shiftY, 7.5, 0.15 * Math.PI, 0.85 * Math.PI);
    context.stroke();
  }
  context.restore();
}

function drawBow(context: CanvasRenderingContext2D, x: number, y: number, color: string) {
  context.save();
  context.fillStyle = color;
  context.lineJoin = "round";
  for (const side of [-1, 1]) {
    const outer = x + side * 18;
    context.beginPath();
    context.moveTo(x, y);
    context.quadraticCurveTo(outer, y - 9, outer, y - 4.5);
    context.lineTo(outer, y + 4.5);
    context.quadraticCurveTo(outer, y + 9, x, y);
    context.closePath();
    context.fill();
  }
  context.beginPath();
  context.arc(x, y, 4, 0, Math.PI * 2);
  context.fill();
  context.restore();
}

function drawAccessory(
  context: CanvasRenderingContext2D,
  pet: PetConfig,
  accent: string,
  eyes: { left: [number, number]; right: [number, number] }
) {
  context.save();
  context.lineCap = "round";
  context.lineJoin = "round";
  if (pet.accessory === "bow") {
    drawBow(context, 60, bowPosition(pet), accent);
  } else if (pet.accessory === "glasses") {
    context.strokeStyle = "#24212a";
    context.lineWidth = 2.5;
    context.beginPath();
    context.arc(eyes.left[0], eyes.left[1], 10.5, 0, Math.PI * 2);
    context.arc(eyes.right[0], eyes.right[1], 10.5, 0, Math.PI * 2);
    context.moveTo(eyes.left[0] + 10.5, eyes.left[1]);
    context.lineTo(eyes.right[0] - 10.5, eyes.right[1]);
    context.stroke();
  } else if (pet.accessory === "headphones") {
    context.strokeStyle = "#24212a";
    context.fillStyle = "#24212a";
    context.lineWidth = 5;
    context.beginPath();
    context.arc(60, 55, 37, Math.PI * 1.12, Math.PI * 1.88);
    context.stroke();
    context.beginPath();
    context.roundRect(20, 54, 12, 22, 6);
    context.roundRect(88, 54, 12, 22, 6);
    context.fill();
  } else if (pet.accessory === "beret") {
    context.fillStyle = accent;
    context.beginPath();
    context.ellipse(60, 24, 27, 8.5, 0, 0, Math.PI * 2);
    context.fill();
    context.beginPath();
    context.arc(60, 16, 3.4, 0, Math.PI * 2);
    context.fill();
  } else if (pet.accessory === "flower") {
    context.fillStyle = accent;
    for (let index = 0; index < 5; index += 1) {
      const angle = (index / 5) * Math.PI * 2;
      context.beginPath();
      context.arc(60 + Math.cos(angle) * 8, 17 + Math.sin(angle) * 8, 6.5, 0, Math.PI * 2);
      context.fill();
    }
    context.fillStyle = "#ffcf5c";
    context.beginPath();
    context.arc(60, 17, 4, 0, Math.PI * 2);
    context.fill();
  } else if (pet.accessory === "halo") {
    context.strokeStyle = "#ffcf5c";
    context.lineWidth = 3;
    context.beginPath();
    context.ellipse(60, 9, 17, 4.5, 0, 0, Math.PI * 2);
    context.stroke();
  } else if (pet.accessory === "leaf") {
    context.fillStyle = "#6fbf68";
    context.beginPath();
    context.ellipse(60, 13, 6, 10, 0.4, 0, Math.PI * 2);
    context.fill();
    context.beginPath();
    context.ellipse(68, 7, 3.5, 6, 0.9, 0, Math.PI * 2);
    context.fill();
  } else if (pet.accessory === "scarf") {
    context.fillStyle = accent;
    context.beginPath();
    context.roundRect(30, 88, 60, 9, 4.5);
    context.fill();
    context.beginPath();
    context.roundRect(66, 94, 9, 16, 3);
    context.fill();
  } else if (pet.accessory === "star") {
    context.fillStyle = "#ffcf5c";
    context.beginPath();
    for (let index = 0; index < 10; index += 1) {
      const radius = index % 2 === 0 ? 11 : 4.6;
      const angle = -Math.PI / 2 + (index * Math.PI) / 5;
      const x = 60 + Math.cos(angle) * radius;
      const y = 15 + Math.sin(angle) * radius;
      if (index === 0) context.moveTo(x, y);
      else context.lineTo(x, y);
    }
    context.closePath();
    context.fill();
  }
  context.restore();
}

export function Pet2DCanvas({
  pet,
  size = "md",
  motion = null,
  sustained = null,
  rotateOnDrag = false
}: {
  pet: PetConfig;
  size?: PetCanvasSize;
  motion?: Motion;
  sustained?: string | null;
  rotateOnDrag?: boolean;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const paletteRef = useRef<HTMLSpanElement>(null);
  const motionRef = useRef<{ kind: string; start: number; nonce: number } | null>(null);
  const gazeRef = useRef({ x: 0, y: 0 });
  const rotationRef = useRef({ yaw: 0, pitch: 0, targetYaw: 0, targetPitch: 0 });
  const dragRotateRef = useRef<{ pointerId: number; lastX: number; lastY: number } | null>(null);
  const reduced = usePrefersReducedMotion();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    if (!motion) return;
    motionRef.current = { ...motion, start: performance.now() };
  }, [motion?.kind, motion?.nonce]);

  useEffect(() => {
    const canvas = canvasRef.current;
    const palette = paletteRef.current;
    if (!canvas || !palette) return;
    const context = canvas.getContext("2d");
    if (!context) {
      setFailed(true);
      return;
    }
    const host = canvas.parentElement;
    const calmed = sustained === "nap" || sustained === "meditate";
    const trackGaze = (event: PointerEvent) => {
      if (calmed) return;
      const rect = host?.getBoundingClientRect();
      if (!rect || rect.width <= 0 || rect.height <= 0) return;
      gazeRef.current = {
        x: Math.max(-1, Math.min(1, ((event.clientX - rect.left) / rect.width) * 2 - 1)),
        y: Math.max(-1, Math.min(1, ((event.clientY - rect.top) / rect.height) * 2 - 1))
      };
    };
    const resetGaze = () => { gazeRef.current = { x: 0, y: 0 }; };
    const beginRotate = (event: PointerEvent) => {
      if (!rotateOnDrag || (event.pointerType === "mouse" && event.button !== 0) || !host) return;
      try { host.setPointerCapture(event.pointerId); } catch { /* optimise */ }
      host.classList.add("is-rotating");
      dragRotateRef.current = { pointerId: event.pointerId, lastX: event.clientX, lastY: event.clientY };
    };
    const movePointer = (event: PointerEvent) => {
      const drag = dragRotateRef.current;
      if (drag && drag.pointerId === event.pointerId) {
        const dx = event.clientX - drag.lastX;
        const dy = event.clientY - drag.lastY;
        drag.lastX = event.clientX;
        drag.lastY = event.clientY;
        const rotation = rotationRef.current;
        rotation.targetYaw += dx * 0.012;
        rotation.targetPitch += dy * 0.006;
        return;
      }
      trackGaze(event);
    };
    const endRotate = (event: PointerEvent) => {
      const drag = dragRotateRef.current;
      if (!drag || drag.pointerId !== event.pointerId) return;
      dragRotateRef.current = null;
      host?.classList.remove("is-rotating");
      try { host?.releasePointerCapture(event.pointerId); } catch { /* released */ }
    };
    const resetRotation = () => {
      const rotation = rotationRef.current;
      rotation.targetYaw = 0;
      rotation.targetPitch = 0;
    };
    host?.addEventListener("pointerdown", beginRotate);
    host?.addEventListener("pointermove", movePointer);
    host?.addEventListener("pointerup", endRotate);
    host?.addEventListener("pointercancel", endRotate);
    host?.addEventListener("pointerleave", resetGaze);
    host?.addEventListener("dblclick", resetRotation);

    let frame = 0;
    let disposed = false;
    let blinkStart = 0;
    let blinkUntil = 0;
    let blinkDuration = 110;
    let nextBlink = performance.now() + 2200 + Math.random() * 3000;
    let winkSide: number | null = null;
    let idle: { kind: string; start: number; duration: number; direction: number } | null = null;
    let nextIdle = performance.now() + 1400 + Math.random() * 2200;
    let last = 0;
    const paletteStyles = getComputedStyle(palette);
    const paletteBase = parseColor(paletteStyles.getPropertyValue("--pet-body"), "#f3e3c8");
    const paletteAccent = parseColor(paletteStyles.getPropertyValue("--pet-accent"), "#24212a");

    const draw = (now: number) => {
      if (disposed) return;
      if (now - last < 15) {
        if (!reduced) frame = requestAnimationFrame(draw);
        return;
      }
      last = now;
      const width = canvas.clientWidth;
      const height = canvas.clientHeight;
      if (width <= 0 || height <= 0) {
        if (!reduced) frame = requestAnimationFrame(draw);
        return;
      }
      const dpr = Math.min(3, window.devicePixelRatio || 1);
      const pixelWidth = Math.round(width * dpr);
      const pixelHeight = Math.round(height * dpr);
      if (canvas.width !== pixelWidth || canvas.height !== pixelHeight) {
        canvas.width = pixelWidth;
        canvas.height = pixelHeight;
      }
      const base = paletteBase;
      const accent = paletteAccent;
      const hslBase = toHsl(base);
      const vivid = pet.vivid && hslBase.s > 0.04;
      const body = vivid ? hsl(hslBase.h, 1, Math.min(0.55, Math.max(0.44, hslBase.l))) : css(base);
      const light = vivid ? hsl(hslBase.h, 1, 0.64) : css(mix(base, { r: 255, g: 255, b: 255 }, 0.26));
      const dark = vivid ? hsl(hslBase.h, 1, 0.36) : css(mix(base, { r: 20, g: 16, b: 22 }, 0.16));

      const time = now / 1000;
      const resting = Boolean(sustained);
      const calmed = sustained === "nap" || sustained === "meditate";
      const gaze = calmed ? { x: 0, y: 0 } : gazeRef.current;
      let x = 0;
      let y = 0;
      let rotate = 0;
      let sx = 1;
      let sy = 1;
      let eyeX = calmed ? 0 : gaze.x * 2.1;
      let eyeY = calmed ? 0 : gaze.y * 1.5;
      if (!reduced) {
        const rhythm = resting ? 0.55 : 1;
        const amount = sustained === "nap" ? 0.024 : 0.013;
        const breath = (Math.sin(time * 1.35 * rhythm) + Math.sin(time * 2.1 * rhythm) * 0.28) * amount;
        sx += breath;
        sy -= breath;
        y += Math.sin(time * 0.85 * rhythm) * 0.7 + Math.sin(time * 1.7 * rhythm) * 0.35;
        rotate += Math.sin(time * 0.31 * rhythm) * 0.012;
        x += gaze.x * 1.6;
        rotate += gaze.x * 0.035;
        if (sustained === "nap") {
          sy -= 0.03;
          y += 0.8;
          rotate = -0.045;
        } else if (sustained === "meditate") {
          y -= Math.sin(time * 1.1) * 1.3;
        } else if (sustained === "dance") {
          rotate += Math.sin(time * 5.2) * 0.16;
          y -= Math.abs(Math.sin(time * 4.1)) * 3.2;
        } else if (sustained === "sing") {
          rotate += Math.sin(time * 3.8) * 0.12;
          y -= Math.abs(Math.sin(time * 3.1)) * 1.8;
        } else if (sustained === "talk") {
          y -= Math.abs(Math.sin(time * 3.2)) * 1.2;
          sy += Math.sin(time * 2.4) * 0.008;
        }
      }
      if (resting) idle = null;

      // Small, irregular idle gestures make the companion read as alive rather
      // than as a looping animation.
      if (!reduced && !resting && !motionRef.current && now > nextIdle) {
        const roll = Math.random();
        const kind = roll < 0.16 ? "hop" : roll < 0.24 ? "spin" : roll < 0.42 ? "look" : roll < 0.58 ? "tilt" : roll < 0.72 ? "stretch" : roll < 0.86 ? "shimmy" : "yawn";
        idle = {
          kind,
          start: now,
          duration: kind === "hop" ? 620 : kind === "spin" ? 900 : 1100 + Math.random() * 700,
          direction: Math.random() < 0.5 ? -1 : 1
        };
        nextIdle = now + 1800 + Math.random() * 2800;
      }

      if (!reduced && idle) {
        const t = (now - idle.start) / idle.duration;
        if (t >= 1) idle = null;
        else {
          const wave = Math.sin(t * Math.PI);
          if (idle.kind === "hop") {
            y -= Math.abs(Math.sin(t * Math.PI * 2)) * 5;
            sy += 0.035 * wave;
          } else if (idle.kind === "spin") {
            motionRef.current = { kind: "spin", start: now, nonce: 0 };
            idle = null;
          } else if (idle.kind === "look") {
            eyeX += idle.direction * 2.6 * wave;
            rotate += idle.direction * 0.035 * wave;
            x += idle.direction * 1.1 * wave;
          } else if (idle.kind === "tilt") {
            rotate += idle.direction * 0.08 * wave;
            sy -= 0.02 * wave;
          } else if (idle.kind === "stretch") {
            sy += 0.055 * wave;
            sx -= 0.035 * wave;
            y -= 1.5 * wave;
          } else if (idle.kind === "shimmy") {
            rotate += Math.sin(t * Math.PI * 8) * 0.035;
            x += Math.sin(t * Math.PI * 8) * 0.7;
          } else if (idle.kind === "yawn") {
            sy -= 0.045 * wave;
            sx += 0.025 * wave;
            eyeY += 0.7 * wave;
          }
        }
      }

      const rotation = rotationRef.current;
      rotation.yaw += (rotation.targetYaw - rotation.yaw) * 0.18;
      rotation.pitch += (rotation.targetPitch - rotation.pitch) * 0.18;
      const yawScale = Math.cos(rotation.yaw);
      const pitchScale = Math.cos(rotation.pitch);
      if (calmed) {
        eyeX = 0;
        eyeY = 0;
      }
      sx *= yawScale;
      sy *= pitchScale;

      const active = motionRef.current;
      if (active) idle = null;
      if (active && !reduced) {
        const duration = active.kind === "spin" ? 900 : active.kind === "roll" ? 950 : active.kind === "backflip" ? 1000 : 800;
        const t = (now - active.start) / duration;
        if (t >= 1) motionRef.current = null;
        else {
          const wave = Math.sin(t * Math.PI);
          if (active.kind === "play") {
            y -= Math.abs(Math.sin(t * Math.PI * 2)) * 16;
            sy += 0.05 * wave;
          } else if (active.kind === "spin") {
            sx *= Math.abs(Math.cos(t * Math.PI));
            sy -= 0.04 * wave;
          } else if (active.kind === "roll") {
            rotate = t * Math.PI * 2;
            x += Math.sin(t * Math.PI) * 16;
          } else if (active.kind === "backflip") {
            rotate = t * Math.PI * 2;
            y -= Math.sin(t * Math.PI) * 14;
          } else if (active.kind === "peek") {
            x -= Math.sin(t * Math.PI) * 12;
            rotate = -0.16 * wave;
          } else if (active.kind === "stretch") {
            sy += 0.16 * wave;
            sx -= 0.1 * wave;
          } else if (active.kind === "dance") {
            rotate = Math.sin(t * Math.PI * 6) * 0.2;
            y -= Math.abs(Math.sin(t * Math.PI * 4)) * 5;
          } else {
            y -= Math.abs(Math.sin(t * Math.PI)) * 8;
            sy += 0.06 * wave;
          }
        }
      }

      if (!reduced && now > nextBlink) {
        blinkStart = now;
        blinkDuration = Math.random() < 0.16 ? 280 : 100;
        blinkUntil = now + blinkDuration;
        winkSide = pet.face === "open" && Math.random() < 0.28 ? (Math.random() < 0.5 ? 0 : 1) : null;
        nextBlink = Math.random() < 0.24
          ? now + blinkDuration + 180
          : now + 2600 + Math.random() * 4200;
      }
      const blink = now < blinkUntil && (pet.face === "open" || pet.shape === "frog")
        ? 1 - Math.sin(Math.PI * Math.min(1, (now - blinkStart) / blinkDuration)) * 0.92
        : 1;

      context.setTransform(dpr, 0, 0, dpr, 0, 0);
      context.clearRect(0, 0, width, height);
      const scale = Math.min(width, height) / 120;
      context.setTransform(dpr * scale, 0, 0, dpr * scale, 0, 0);

      const path = shapePath(pet.shape);
      const positions = eyePositions(pet);
      context.save();
      context.translate(60 + x, 60 + y);
      context.rotate(rotate);
      context.scale(sx, sy);
      context.translate(-60, -60);

      // contact shadow
      context.save();
      context.filter = "blur(2px)";
      context.fillStyle = "rgb(0 0 0 / .28)";
      context.beginPath();
      context.ellipse(60, 108, 31, 5, 0, 0, Math.PI * 2);
      context.fill();
      context.restore();

      if (pet.glow !== "none") {
        context.save();
        context.filter = `blur(${pet.glow === "strong" ? 4 : 2.4}px)`;
        context.globalAlpha = pet.glow === "strong" ? 0.82 : 0.55;
        context.fillStyle = body;
        context.translate(60, 60);
        context.scale(pet.glow === "strong" ? 1.04 : 1.025, pet.glow === "strong" ? 1.04 : 1.025);
        context.translate(-60, -60);
        context.fill(path);
        context.restore();
      }

      const gradient = context.createLinearGradient(24, 22, 98, 105);
      gradient.addColorStop(0, light);
      gradient.addColorStop(0.55, body);
      gradient.addColorStop(1, dark);
      context.fillStyle = gradient;
      context.fill(path);

      context.save();
      context.clip(path);
      if (!vivid) {
        const glow = context.createRadialGradient(42, 36, 2, 42, 36, 52);
        glow.addColorStop(0, "rgb(255 255 255 / .18)");
        glow.addColorStop(1, "rgb(255 255 255 / 0)");
        context.fillStyle = glow;
        context.fillRect(0, 0, 120, 120);
      }
      const shade = context.createLinearGradient(0, 65, 0, 112);
      shade.addColorStop(0, "rgb(0 0 0 / 0)");
      shade.addColorStop(1, "rgb(0 0 0 / .16)");
      context.fillStyle = shade;
      context.fillRect(0, 0, 120, 120);
      const pattern = fiberPattern(context, pet.furDensity);
      if (pattern) {
        context.globalCompositeOperation = "multiply";
        context.globalAlpha = (vivid ? 0.08 : 0.13) * (pet.furDensity === "soft" ? 0.7 : pet.furDensity === "shaggy" ? 1.35 : 1);
        context.fillStyle = pattern;
        context.fillRect(0, 0, 120, 120);
      }
      context.restore();

      context.strokeStyle = dark;
      context.globalAlpha = 0.3;
      context.lineWidth = 0.8;
      context.stroke(path);
      context.globalAlpha = 1;

      drawEyes(context, pet, positions, blink, winkSide, eyeX, eyeY);
      drawAccessory(context, pet, css(accent), positions);
      context.restore();

      if (!reduced) frame = requestAnimationFrame(draw);
    };

    frame = requestAnimationFrame(draw);
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      host?.removeEventListener("pointerdown", beginRotate);
      host?.removeEventListener("pointermove", movePointer);
      host?.removeEventListener("pointerup", endRotate);
      host?.removeEventListener("pointercancel", endRotate);
      host?.removeEventListener("pointerleave", resetGaze);
      host?.removeEventListener("dblclick", resetRotation);
    };
  }, [pet, reduced, sustained]);

  if (failed) return <PetFallback pet={pet} size={size} />;

  return <>
    <span ref={paletteRef} className={`pet-2d__palette pet-body-color-${pet.bodyColor} pet-accent-color-${pet.accentColor}`} aria-hidden="true" />
    <canvas ref={canvasRef} className="pet-2d__surface" role="img" aria-hidden="true" />
  </>;
}
