"use client";

import { useEffect, useId, useRef, useState } from "react";
import { usePrefersReducedMotion } from "../../shell/use-reduced-motion";
import { buildPetScene, loadThree, updatePetFace, type PetSceneHandle, type ThreeModule } from "./pet-canvas-scene";
import type { PetCanvasSize } from "./PetFallback";
import { Pet2DCanvas } from "./Pet2DCanvas";
import { PET_BODY_HEX, type PetConfig } from "./pet-model";
import { saturatedHex } from "./pet-colors";


type CanvasMotion = "pet" | "play" | "feed" | "nap" | "dance" | "talk" | "bath" | "boop" | "spin" | "stretch" | "sing" | "peek" | "meditate" | "roll" | "backflip" | "custom";

interface Pose {
  x: number;
  y: number;
  z: number;
  rx: number;
  ry: number;
  rz: number;
  sx: number;
  sy: number;
  sz: number;
}

let threePromise: Promise<ThreeModule> | null = null;

/** Three is heavy; keep the module promise across scene rebuilds, but never
 * cache a failed load or a transient optimizer error forever. */
function getThree(): Promise<ThreeModule> {
  if (!threePromise) {
    threePromise = loadThree().catch((error) => {
      threePromise = null;
      throw error;
    });
  }
  return threePromise;
}

const DURATIONS: Record<CanvasMotion, number> = {
  pet: 620,
  play: 1050,
  feed: 760,
  nap: 1700,
  dance: 980,
  talk: 720,
  bath: 820,
  boop: 520,
  spin: 950,
  stretch: 900,
  sing: 880,
  peek: 820,
  meditate: 1600,
  roll: 950,
  backflip: 1080,
  custom: 760
};

const easeInOut = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
const bounce = (t: number) => Math.abs(Math.sin(t * Math.PI));

function motionPose(kind: CanvasMotion, t: number, direction: number): Pose {
  const pose: Pose = { x: 0, y: 0, z: 0, rx: 0, ry: 0, rz: 0, sx: 1, sy: 1, sz: 1 };
  const wave = Math.sin(t * Math.PI);
  switch (kind) {
    case "play":
      pose.y = bounce(t * 2) * 0.28 * (1 - t * 0.25);
      pose.sy += 0.06 * wave;
      pose.sx -= 0.04 * wave;
      pose.sz -= 0.04 * wave;
      break;
    case "spin":
      pose.ry = direction * easeInOut(t) * Math.PI * 2;
      pose.sx -= 0.05 * wave;
      pose.sy -= 0.05 * wave;
      pose.sz -= 0.05 * wave;
      break;
    case "dance":
      pose.rz = Math.sin(t * Math.PI * 6) * 0.24 * (1 - t * 0.3);
      pose.y = bounce(t * 4) * 0.1;
      break;
    case "boop":
      pose.sy -= 0.2 * wave;
      pose.sx += 0.14 * wave;
      pose.sz += 0.12 * wave;
      break;
    case "stretch":
      pose.sy += 0.18 * wave;
      pose.sx -= 0.1 * wave;
      pose.sz -= 0.08 * wave;
      pose.y -= 0.06 * wave;
      break;
    case "peek":
      pose.x = -0.2 * wave;
      pose.ry = -0.42 * wave;
      pose.sy -= 0.03 * wave;
      break;
    case "roll":
      pose.rz = direction * easeInOut(t) * Math.PI * 2;
      pose.x = direction * Math.sin(t * Math.PI) * 0.28;
      pose.y = Math.sin(t * Math.PI) * 0.1;
      break;
    case "backflip":
      pose.rx = direction * easeInOut(t) * Math.PI * 2;
      pose.y = Math.sin(t * Math.PI) * 0.34;
      pose.sy += 0.05 * Math.sin(t * Math.PI);
      break;
    case "nap":
      pose.sy -= 0.08 * easeInOut(t);
      pose.y += 0.04 * easeInOut(t);
      pose.rz = -0.08 * easeInOut(t);
      break;
    case "feed":
      pose.sy -= Math.abs(Math.sin(t * Math.PI * 6)) * 0.035 * (1 - t);
      pose.x = Math.sin(t * Math.PI * 6) * 0.03 * (1 - t);
      break;
    case "bath":
      pose.rz = Math.sin(t * Math.PI * 12) * 0.06 * (1 - t);
      pose.x = Math.sin(t * Math.PI * 12) * 0.05 * (1 - t);
      break;
    case "talk":
      pose.y = bounce(t * 3) * 0.06;
      pose.sy += 0.02 * wave;
      break;
    case "sing":
      pose.rz = Math.sin(t * Math.PI * 4) * 0.13;
      pose.sy += 0.03 * wave;
      break;
    case "meditate":
      pose.y = 0.06 * Math.sin(t * Math.PI);
      pose.sx += 0.02 * Math.sin(t * Math.PI * 2);
      break;
    case "pet":
    case "custom":
    default:
      pose.y = bounce(t) * 0.12;
      pose.sy += 0.07 * wave;
      pose.sx -= 0.05 * wave;
      pose.sz -= 0.05 * wave;
      break;
  }
  return pose;
}

/** A real 3D companion rendered on a WebGL canvas. */
export function PetCanvas({
  pet,
  size = "md",
  className = "",
  motion = null,
  sustained = null,
  rotateOnDrag = false
}: {
  pet: PetConfig;
  size?: PetCanvasSize;
  className?: string;
  motion?: { kind: string; nonce: number } | null;
  sustained?: string | null;
  rotateOnDrag?: boolean;
}) {
  const filterId = useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const paletteRef = useRef<HTMLSpanElement>(null);
  const sceneRef = useRef<{ T: ThreeModule; handle: PetSceneHandle } | null>(null);
  const motionRef = useRef<{ kind: CanvasMotion; start: number; direction: number } | null>(null);
  const nextHopRef = useRef(0);
  const gazeRef = useRef({ x: 0, y: 0 });
  const rotationRef = useRef({ yaw: 0, pitch: 0, targetYaw: 0, targetPitch: 0 });
  const dragRotateRef = useRef<{ pointerId: number; lastX: number; lastY: number } | null>(null);
  const [rotating, setRotating] = useState(false);
  const reduced = usePrefersReducedMotion();
  const [animationsOff, setAnimationsOff] = useState(false);
  const [failed, setFailed] = useState(false);
  const [sceneVersion, setSceneVersion] = useState(0);
  const [retry, setRetry] = useState(0);
  const retriedLoad = useRef(false);
  const animated = !reduced && !animationsOff;
  const use3D = pet.renderer !== "2d";
  const structureKey = JSON.stringify({
    shape: pet.shape,
    bodyColor: pet.bodyColor,
    accentColor: pet.accentColor,
    accessory: pet.accessory,
    finish: pet.finish,
    furDensity: pet.furDensity,
    vivid: pet.vivid
  });
  const furScale = pet.furDensity === "soft" ? 1.7 : pet.furDensity === "shaggy" ? 3.4 : 2.4;
  const glowColor = pet.vivid ? saturatedHex(PET_BODY_HEX[pet.bodyColor]) : PET_BODY_HEX[pet.bodyColor];

  useEffect(() => {
    const shell = document.querySelector(".shell");
    if (!shell) return;
    const update = () => setAnimationsOff(
      shell.getAttribute("data-animations") === "off" || shell.getAttribute("data-perf") === "ultra"
    );
    update();
    const observer = new MutationObserver(update);
    observer.observe(shell, { attributes: true, attributeFilter: ["data-animations", "data-perf"] });
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!use3D) {
      sceneRef.current?.handle.dispose();
      sceneRef.current = null;
      return;
    }
    const canvas = canvasRef.current;
    const palette = paletteRef.current;
    if (!canvas || !palette) return;
    let cancelled = false;
    const previous = sceneRef.current?.handle ?? null;
    setFailed(false);

    void (async () => {
      let stage: "load" | "build" = "load";
      try {
        const T = await getThree();
        if (cancelled) return;
        stage = "build";
        const styles = getComputedStyle(palette);
        const bodyColor = styles.getPropertyValue("--pet-body").trim() || "#f3e3c8";
        const accentColor = styles.getPropertyValue("--pet-accent").trim() || "#24212a";
        const handle = buildPetScene(T, { canvas, pet, bodyColor, accentColor });
        if (cancelled) {
          handle.dispose();
          return;
        }
        retriedLoad.current = false;
        // Keep the old companion on screen until the replacement exists, then
        // swap and bump the version so the animation loop picks it up.
        sceneRef.current = { T, handle };
        previous?.dispose();
        setSceneVersion((value) => value + 1);
      } catch {
        if (cancelled) return;
        if (stage === "load" && !retriedLoad.current) {
          retriedLoad.current = true;
          setRetry((value) => value + 1);
        } else {
          setFailed(true);
        }
      }
    })();

    return () => {
      cancelled = true;
    };
  }, [structureKey, retry, use3D]);

  useEffect(() => () => {
    sceneRef.current?.handle.dispose();
    sceneRef.current = null;
  }, []);

  useEffect(() => {
    if (!use3D) return;
    const scene = sceneRef.current;
    if (!scene) return;
    updatePetFace(scene.T, scene.handle, pet.face);
  }, [pet.face, sceneVersion, use3D]);

  useEffect(() => {
    const kind = motion?.kind as CanvasMotion | undefined;
    if (!kind || !(kind in DURATIONS)) return;
    motionRef.current = {
      kind,
      start: performance.now(),
      direction: motion!.nonce % 2 === 0 ? 1 : -1
    };
  }, [motion?.kind, motion?.nonce]);

  useEffect(() => {
    const scene = sceneRef.current;
    const canvas = canvasRef.current;
    if (!use3D || !scene || !canvas || !sceneVersion) return;
    const { handle } = scene;
    let frame = 0;
    let disposed = false;
    let width = 0;
    let height = 0;
    let nextBlink = performance.now() + 2_400 + Math.random() * 3_200;
    let blinkStart = 0;
    let blinkUntil = 0;
    let blinkDuration = 105;
    let winkThisBlink = false;
    let winkSide = 0;
    let idle: { kind: string; start: number; duration: number; direction: number } | null = null;
    let nextIdle = performance.now() + 1_800 + Math.random() * 2_400;
    nextHopRef.current = performance.now() + 4_000 + Math.random() * 5_000;

    const resize = () => {
      const bounds = canvas.getBoundingClientRect();
      width = Math.max(1, Math.round(bounds.width));
      height = Math.max(1, Math.round(bounds.height));
      handle.renderer.setPixelRatio(Math.min(3, window.devicePixelRatio || 1));
      handle.renderer.setSize(width, height, false);
      handle.camera.aspect = width / height;
      handle.camera.updateProjectionMatrix();
    };
    resize();

    const draw = (now: number) => {
      if (disposed) return;
      const bounds = canvas.getBoundingClientRect();
      if (Math.round(bounds.width) !== width || Math.round(bounds.height) !== height) resize();

      const live = animated;
      const resting = Boolean(sustained);
      const calmed = sustained === "nap" || sustained === "meditate";
      const time = now / 1000;
      const pose: Pose = {
        x: 0, y: 0, z: 0,
        rx: Math.sin(time * 0.62) * 0.018,
        ry: 0,
        rz: Math.sin(time * 0.44) * 0.012,
        sx: 1, sy: 1, sz: 1
      };
      if (live) {
        const rhythm = resting ? 0.55 : 1;
        const amount = sustained === "nap" ? 0.026 : 0.014;
        const breath = (Math.sin(time * 1.35 * rhythm) + Math.sin(time * 2.1 * rhythm) * 0.28) * amount;
        pose.sx += breath;
        pose.sz += breath;
        pose.sy -= breath * 0.8;
        pose.y += Math.sin(time * 0.85 * rhythm) * 0.012 + Math.sin(time * 1.7 * rhythm) * 0.006;
        pose.rz += Math.sin(time * 0.31 * rhythm) * 0.014;
        if (sustained === "nap") {
          pose.sy -= 0.035;
          pose.y -= 0.018;
          pose.rz = -0.05;
        } else if (sustained === "meditate") {
          pose.y += Math.sin(time * 1.1) * 0.02;
          pose.sx += 0.012 * Math.sin(time * 0.8);
        } else if (sustained === "dance") {
          pose.rz += Math.sin(time * 5.2) * 0.17;
          pose.y += Math.abs(Math.sin(time * 4.1)) * 0.022;
        } else if (sustained === "sing") {
          pose.rz += Math.sin(time * 3.8) * 0.13;
          pose.y += Math.abs(Math.sin(time * 3.1)) * 0.014;
        } else if (sustained === "talk") {
          pose.y += Math.abs(Math.sin(time * 3.2)) * 0.012;
          pose.sy += Math.sin(time * 2.4) * 0.008;
        }
      }
      if (resting) idle = null;

      if (live && !resting && !motionRef.current && now > nextIdle) {
        const roll = Math.random();
        const kind = roll < 0.2 ? "look" : roll < 0.4 ? "tilt" : roll < 0.58 ? "stretch" : roll < 0.74 ? "shimmy" : "yawn";
        idle = {
          kind,
          start: now,
          duration: 1_000 + Math.random() * 800,
          direction: Math.random() < 0.5 ? 1 : -1
        };
        nextIdle = now + 2_200 + Math.random() * 2_600;
      }
      if (live && idle) {
        const t = (now - idle.start) / idle.duration;
        if (t >= 1) idle = null;
        else {
          const wave = Math.sin(t * Math.PI);
          if (idle.kind === "look") {
            pose.ry += idle.direction * 0.18 * wave;
            pose.x += idle.direction * 0.025 * wave;
          } else if (idle.kind === "tilt") {
            pose.rz += idle.direction * 0.1 * wave;
          } else if (idle.kind === "stretch") {
            pose.sy += 0.07 * wave;
            pose.sx -= 0.035 * wave;
            pose.y -= 0.02 * wave;
          } else if (idle.kind === "shimmy") {
            pose.rz += Math.sin(t * Math.PI * 8) * 0.04;
            pose.x += Math.sin(t * Math.PI * 8) * 0.012;
          } else if (idle.kind === "yawn") {
            pose.sy -= 0.04 * wave;
            pose.sx += 0.02 * wave;
          }
        }
      }

      const active = motionRef.current;
      if (active) idle = null;
      if (active) {
        const t = (now - active.start) / DURATIONS[active.kind];
        if (t >= 1 || !live) {
          motionRef.current = null;
        } else {
          const extra = motionPose(active.kind, Math.max(0, t), active.direction);
          pose.x += extra.x;
          pose.y += extra.y;
          pose.z += extra.z;
          pose.rx += extra.rx;
          pose.ry += extra.ry;
          pose.rz += extra.rz;
          pose.sx *= extra.sx;
          pose.sy *= extra.sy;
          pose.sz *= extra.sz;
        }
      }

      if (live && !resting && !motionRef.current && now > nextHopRef.current) {
        if (Math.random() < (pet.quiet ? 0.3 : 0.85)) {
          const choices: CanvasMotion[] = ["play", "spin", "roll", "peek", "backflip", "play"];
          motionRef.current = {
            kind: choices[Math.floor(Math.random() * choices.length)]!,
            start: now,
            direction: Math.random() < 0.5 ? 1 : -1
          };
        }
        nextHopRef.current = now + 6_000 + Math.random() * 7_000;
      }

      const rotation = rotationRef.current;
      rotation.yaw += (rotation.targetYaw - rotation.yaw) * 0.18;
      rotation.pitch += (rotation.targetPitch - rotation.pitch) * 0.18;
      pose.ry += rotation.yaw;
      pose.rx += rotation.pitch;

      const gaze = calmed || dragRotateRef.current ? { x: 0, y: 0 } : gazeRef.current;
      pose.ry += gaze.x * 0.26;
      pose.rx += gaze.y * 0.12;
      pose.x += gaze.x * 0.04;

      handle.root.position.set(pose.x, pose.y, pose.z);
      handle.root.rotation.set(pose.rx, pose.ry, pose.rz);
      handle.root.scale.set(pose.sx, pose.sy, pose.sz);
      // The face is mounted on the body surface, so it turns and hides with
      // the body naturally instead of hovering in front of it.
      handle.face.position.set(gaze.x * 0.03, gaze.y * 0.02, 0);

      const lift = Math.max(0, pose.y);
      handle.shadow.position.x = pose.x * 0.5;
      handle.shadow.scale.setScalar(Math.max(0.55, 1 - lift * 1.6));
      handle.shadowMaterial.opacity = 0.45 * Math.max(0.25, 1 - lift * 2.2);

      if (live) {
        if (now > nextBlink) {
          blinkStart = now;
          blinkDuration = Math.random() < 0.15 ? 280 : 105;
          blinkUntil = now + blinkDuration;
          winkThisBlink = pet.face === "open" && Math.random() < 0.3;
          winkSide = Math.random() < 0.5 ? 0 : 1;
          nextBlink = Math.random() < 0.22
            ? now + blinkDuration + 170
            : now + 2_600 + Math.random() * 4_000;
        }
        const blinking = now < blinkUntil;
        const canBlink = pet.face === "open" || pet.shape === "frog";
        const closedScale = blinking
          ? 1 - Math.sin(Math.PI * Math.min(1, (now - blinkStart) / blinkDuration)) * 0.92
          : 1;
        handle.eyePivots.forEach((pivot, index) => {
          const eyeBlink = blinking && canBlink && (!winkThisBlink || index === winkSide) ? closedScale : 1;
          pivot.scale.set(1, eyeBlink, 1);
        });
      } else {
        for (const pivot of handle.eyePivots) pivot.scale.set(1, 1, 1);
      }

      handle.renderer.render(handle.scene, handle.camera);
      if (animated) frame = requestAnimationFrame(draw);
    };

    const onLost = (event: Event) => {
      event.preventDefault();
      setFailed(true);
    };
    const onRestored = () => {
      setFailed(false);
      setRetry((value) => value + 1);
    };
    canvas.addEventListener("webglcontextlost", onLost);
    canvas.addEventListener("webglcontextrestored", onRestored);
    frame = requestAnimationFrame(draw);

    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      canvas.removeEventListener("webglcontextlost", onLost);
      canvas.removeEventListener("webglcontextrestored", onRestored);
    };
  }, [sceneVersion, animated, pet.face, pet.quiet, use3D]);

  const trackGaze = (event: React.PointerEvent<HTMLSpanElement>) => {
    if (reduced) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return;
    gazeRef.current = {
      x: Math.max(-1, Math.min(1, ((event.clientX - rect.left) / rect.width) * 2 - 1)),
      y: Math.max(-1, Math.min(1, ((event.clientY - rect.top) / rect.height) * 2 - 1))
    };
  };

  const resetGaze = () => {
    gazeRef.current = { x: 0, y: 0 };
  };

  const beginRotate = (event: React.PointerEvent<HTMLSpanElement>) => {
    if (!rotateOnDrag || (event.pointerType === "mouse" && event.button !== 0)) return;
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is an optimisation.
    }
    dragRotateRef.current = { pointerId: event.pointerId, lastX: event.clientX, lastY: event.clientY };
    setRotating(true);
  };

  const movePointer = (event: React.PointerEvent<HTMLSpanElement>) => {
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

  const endRotate = (event: React.PointerEvent<HTMLSpanElement>) => {
    const drag = dragRotateRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    dragRotateRef.current = null;
    try {
      event.currentTarget.releasePointerCapture(event.pointerId);
    } catch {
      // Already released.
    }
    setRotating(false);
  };

  const resetRotation = () => {
    const rotation = rotationRef.current;
    rotation.targetYaw = 0;
    rotation.targetPitch = 0;
  };

  if (failed || !use3D) {
    return (
      <span
        className={`pet-canvas pet-canvas--${size}${className ? ` ${className}` : ""}`}
        data-render="2d"
        data-fur={pet.furDensity}
        data-glow={pet.glow}
        data-vivid={pet.vivid ? "true" : undefined}
        data-rotatable={rotateOnDrag ? "true" : undefined}
        style={{"--pet-glow-color": glowColor} as React.CSSProperties}
      >
        <Pet2DCanvas pet={pet} size={size} motion={motion} sustained={sustained} rotateOnDrag={rotateOnDrag} />
      </span>
    );
  }

  return (
    <span
      className={`pet-canvas pet-canvas--${size}${className ? ` ${className}` : ""}${rotating ? " is-rotating" : ""}`}
      data-render="3d"
      data-fur={pet.furDensity}
      data-glow={pet.glow}
      data-vivid={pet.vivid ? "true" : undefined}
      data-rotatable={rotateOnDrag ? "true" : undefined}
      style={{"--pet-glow-color": glowColor} as React.CSSProperties}
      onPointerDown={beginRotate}
      onPointerMove={movePointer}
      onPointerUp={endRotate}
      onPointerCancel={endRotate}
      onPointerLeave={resetGaze}
      onDoubleClick={resetRotation}
    >
      <span
        ref={paletteRef}
        className={`pet-canvas__palette pet-body-color-${pet.bodyColor} pet-accent-color-${pet.accentColor}`}
        aria-hidden="true"
      />
      <svg className="pet-canvas__filter" aria-hidden="true" focusable="false">
        <defs>
          <filter id={filterId} x="-15%" y="-15%" width="130%" height="130%">
            <feTurbulence type="fractalNoise" baseFrequency={pet.furDensity === "shaggy" ? 1.05 : 0.9} numOctaves="2" seed="7" result="noise" />
            <feDisplacementMap in="SourceGraphic" in2="noise" scale={furScale} xChannelSelector="R" yChannelSelector="G" />
          </filter>
        </defs>
      </svg>
      <canvas ref={canvasRef} className="pet-canvas__surface" style={{ filter: `url(#${filterId})` }} role="img" aria-hidden="true" />
    </span>
  );
}
