import { useEffect, useRef, useState } from "react";
import { createPortal, flushSync } from "react-dom";
import { motion } from "motion/react";
import { AppIcon } from "../apps/AppTile";
import { FileArtwork, FolderArtwork } from "../apps/files/icons";
import type { ShellApp } from "../apps/useShellApps";

export interface FlightRect { left: number; top: number; width: number; height: number }

export interface DropFlight {
  id: number;
  kind: "app" | "file" | "directory";
  from: FlightRect;
  to: FlightRect;
  app?: ShellApp | undefined;
  fileName?: string | undefined;
  folderId?: string | undefined;
  sourceId?: string | undefined;
}

export function rectOf(element: Element | null | undefined): FlightRect | null {
  if (!element) return null;
  const rect = element.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return null;
  return { left: rect.left, top: rect.top, width: rect.width, height: rect.height };
}

/** A square flight origin centred on the pointer at the moment of dropping. */
export function pointerRect(x: number, y: number, size: number): FlightRect {
  return { left: x - size / 2, top: y - size / 2, width: size, height: size };
}

export function motionDisabled(): boolean {
  if (typeof document === "undefined" || typeof window === "undefined") return true;
  return document.body.classList.contains("animations-off")
    || document.querySelector(".shell")?.getAttribute("data-animations") === "off"
    || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
}

/** Shows a short-lived clone of an app or file flying from its source into a folder. */
export function useDropFlight(duration = 460) {
  const [flight, setFlight] = useState<DropFlight | null>(null);
  const timer = useRef<number | undefined>(undefined);
  const counter = useRef(0);
  useEffect(() => () => { if (timer.current !== undefined) window.clearTimeout(timer.current); }, []);
  function play(input: Omit<DropFlight, "id">) {
    if (motionDisabled()) return;
    if (timer.current !== undefined) window.clearTimeout(timer.current);
    counter.current += 1;
    setFlight({ ...input, id: counter.current });
    timer.current = window.setTimeout(() => { setFlight(null); timer.current = undefined; }, duration);
  }
  return { flight, play };
}

/** Briefly marks an app that was dragged out of a folder so it visibly pops back onto the grid. */
export function useAppReturnHighlight(duration = 380) {
  const [appId, setAppId] = useState<string | null>(null);
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => { if (timer.current !== undefined) window.clearTimeout(timer.current); }, []);
  function highlight(id: string) {
    if (motionDisabled()) return;
    if (timer.current !== undefined) window.clearTimeout(timer.current);
    setAppId(id);
    timer.current = window.setTimeout(() => { setAppId(null); timer.current = undefined; }, duration);
  }
  return { returningApp: appId, highlightReturningApp: highlight };
}

export function DropFlightGhost({ flight }: { flight: DropFlight | null }) {
  if (!flight || typeof document === "undefined") return null;
  const { from, to } = flight;
  const dx = to.left + to.width / 2 - (from.left + from.width / 2);
  const dy = to.top + to.height / 2 - (from.top + from.height / 2);
  const midX = dx * 0.9;
  const midY = dy - 44;
  return createPortal(
    <motion.div key={flight.id} className={`folder-drop-ghost folder-drop-ghost--${flight.kind}`} aria-hidden="true"
      style={{ position: "fixed", left: 0, top: 0, width: from.width, height: from.height, zIndex: 96 }}
      initial={{ x: from.left, y: from.top, scale: 1, opacity: 1 }}
      animate={{
        x: [from.left, from.left + midX, from.left + dx],
        y: [from.top, from.top + midY, from.top + dy],
        scale: [1, 0.6, flight.kind === "app" ? 0.12 : 0.18],
        opacity: [1, 1, 0]
      }}
      transition={{ duration: 0.34, times: [0, 0.48, 1], ease: [0.22, 0.61, 0.36, 1] }}>
      <span className="folder-drop-ghost__art">
        {flight.kind === "app" && flight.app
          ? <AppIcon app={flight.app} />
          : flight.kind === "directory"
            ? <FolderArtwork count={0} />
            : <FileArtwork name={flight.fileName ?? "file"} className="folder-drop-ghost__file-art" />}
      </span>
    </motion.div>,
    document.body
  );
}

/**
 * Runs a folder open/close update through the View Transitions API so the
 * desktop/launcher folder tile can morph into the opened folder card.
 */
export function runFolderViewTransition(update: () => void, cleanup?: () => void) {
  if (typeof document === "undefined") { update(); cleanup?.(); return; }
  const start = document.startViewTransition?.bind(document);
  const shell = document.querySelector<HTMLElement>(".shell");
  const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
  if (!start || reduced || shell?.dataset.perf === "ultra" || shell?.dataset.animations === "off" || document.body.classList.contains("animations-off")) {
    update();
    cleanup?.();
    return;
  }
  const root = document.documentElement;
  root.dataset.folderTransition = "true";
  let done = false;
  const finish = () => {
    if (done) return;
    done = true;
    delete root.dataset.folderTransition;
    cleanup?.();
  };
  try {
    const transition = start(() => { flushSync(update); });
    window.setTimeout(finish, 1600);
    void transition.ready.catch(() => {});
    void transition.finished.catch(() => {}).finally(finish);
  } catch {
    finish();
    update();
  }
}
