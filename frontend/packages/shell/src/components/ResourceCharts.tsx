import { useEffect, useId, useRef, useState } from "react";
import { useOptionalShell } from "../shell/ShellContext";
import "./resource-charts.css";

const PLOT_WIDTH = 320;
const PLOT_HEIGHT = 120;
const PLOT_BOTTOM = PLOT_HEIGHT + 8;
const PLOT_RESOLUTION = 72;
const SLIDE_MS = 1000;

export function formatNumber(locale: string, value: number): string {
  return new Intl.NumberFormat(locale, { maximumFractionDigits: 1 }).format(value);
}

export function numericValues(values: readonly (number | null)[]): number[] {
  const result: number[] = [];
  for (const entry of values) {
    if (typeof entry === "number" && Number.isFinite(entry)) result.push(entry);
  }
  return result;
}

export function domainMaxFor(id: string, values: readonly number[]): number {
  const peak = values.length ? Math.max(...values) : 0;
  if (id === "memory") return peak <= 100 ? 100 : Math.ceil(peak / 10) * 10;
  if (id === "cpu") return Math.max(100, Math.ceil(peak / 50) * 50);
  if (id === "network" || id === "disk") {
    let max = 64 * 1024;
    while (max < peak * 1.15) max *= 2;
    return max;
  }
  return Math.max(50, Math.ceil(peak / 10) * 10);
}

/** Smooth cubic path so the activity surface reads as a liquid instead of a polyline. */
function smoothPath(points: readonly (readonly [number, number])[]): string {
  if (!points.length) return "";
  if (points.length === 1) return `M ${points[0]![0]} ${points[0]![1]}`;
  let path = `M ${points[0]![0]} ${points[0]![1]}`;
  for (let index = 0; index < points.length - 1; index += 1) {
    const previous = points[index - 1] ?? points[index]!;
    const current = points[index]!;
    const next = points[index + 1]!;
    const after = points[index + 2] ?? next;
    const control1X = current[0] + (next[0] - previous[0]) / 6;
    const control1Y = current[1] + (next[1] - previous[1]) / 6;
    const control2X = next[0] - (after[0] - current[0]) / 6;
    const control2Y = next[1] - (after[1] - current[1]) / 6;
    path += ` C ${control1X} ${control1Y}, ${control2X} ${control2Y}, ${next[0]} ${next[1]}`;
  }
  return path;
}

function resample(values: readonly number[], count: number): number[] {
  if (!values.length) return Array.from({ length: count }, () => 0);
  if (values.length === 1) return Array.from({ length: count }, () => values[0]!);
  if (values.length === count) return values.slice();
  const result: number[] = [];
  for (let index = 0; index < count; index += 1) {
    const position = (index / (count - 1)) * (values.length - 1);
    const lower = Math.floor(position);
    const upper = Math.min(values.length - 1, lower + 1);
    const fraction = position - lower;
    result.push(values[lower]! + (values[upper]! - values[lower]!) * fraction);
  }
  return result;
}

const LIQUID_WAVE = 0.013;

function waveOffset(index: number, phase: number, amplitude: number, max: number, count = PLOT_RESOLUTION): number {
  if (!amplitude) return 0;
  const progress = count > 1 ? index / (count - 1) : 0;
  // Gentle swell with zero movement at the newest point so the right edge
  // always matches the displayed current value.
  const envelope = Math.sin(Math.max(0, Math.min(1, progress)) * Math.PI);
  return (Math.sin(index * 0.42 + phase) * 0.55 + Math.sin(index * 0.19 - phase * 0.68 + 1.4) * 0.45)
    * envelope * amplitude * max;
}

function geometryFor(values: readonly number[], max: number, phase = 0, wave = 0): { line: string; area: string } {
  const safeMax = Math.max(1, max);
  const step = PLOT_WIDTH / Math.max(1, values.length - 1);
  const points = values.map((value, index) => {
    const organic = value + waveOffset(index, phase, wave, safeMax, values.length);
    const safe = Math.max(0, Math.min(safeMax, organic));
    return [index * step, PLOT_HEIGHT - (safe / safeMax) * PLOT_HEIGHT] as const;
  });
  const line = smoothPath(points);
  const area = line ? `${line} L ${PLOT_WIDTH} ${PLOT_BOTTOM} L 0 ${PLOT_BOTTOM} Z` : "";
  return { line, area };
}

function geometryWindow(values: readonly number[], max: number, phase: number, wave: number, windowSize: number): { line: string; area: string } {
  if (!values.length) return { line: "", area: "" };
  const safeMax = Math.max(1, max);
  const count = values.length;
  const slots = Math.max(2, Math.min(windowSize, count));
  const step = PLOT_WIDTH / (slots - 1);
  const points = values.map((value, index) => {
    const organic = value + waveOffset(index, phase, wave, safeMax, count);
    const safe = Math.max(0, Math.min(safeMax, organic));
    const x = PLOT_WIDTH - (count - 1 - index) * step;
    return [x, PLOT_HEIGHT - (safe / safeMax) * PLOT_HEIGHT] as const;
  });
  const line = smoothPath(points);
  const xFirst = points[0]?.[0] ?? PLOT_WIDTH;
  const area = line ? `${line} L ${PLOT_WIDTH} ${PLOT_BOTTOM} L ${xFirst} ${PLOT_BOTTOM} Z` : "";
  return { line, area };
}

function geometryWindowSlide(from: readonly number[], toLast: number, nextCount: number, max: number, phase: number, wave: number, windowSize: number, progress: number): { line: string; area: string } {
  if (!from.length) return geometryWindow([toLast], max, phase, wave, windowSize);
  const safeMax = Math.max(1, max);
  const count = from.length;
  const oldSlots = Math.max(2, Math.min(windowSize, count));
  const oldStep = PLOT_WIDTH / (oldSlots - 1);
  const nextSlots = Math.max(2, Math.min(windowSize, nextCount));
  const nextStep = PLOT_WIDTH / (nextSlots - 1);
  const points: [number, number][] = from.map((value, index) => {
    const organic = value + waveOffset(index, phase, wave, safeMax, count + 1);
    const safe = Math.max(0, Math.min(safeMax, organic));
    const oldX = PLOT_WIDTH - (count - 1 - index) * oldStep;
    const newX = PLOT_WIDTH - (count - index) * nextStep;
    return [oldX + (newX - oldX) * progress, PLOT_HEIGHT - (safe / safeMax) * PLOT_HEIGHT];
  });
  const newSafe = Math.max(0, Math.min(safeMax, toLast));
  points.push([PLOT_WIDTH + (1 - progress) * nextStep, PLOT_HEIGHT - (newSafe / safeMax) * PLOT_HEIGHT]);
  const line = smoothPath(points);
  const firstX = points[0]![0];
  const lastX = points[points.length - 1]![0];
  const area = line ? `${line} L ${lastX} ${PLOT_BOTTOM} L ${firstX} ${PLOT_BOTTOM} Z` : "";
  return { line, area };
}

function nearlyEqual(left: readonly number[], right: readonly number[]): boolean {
  if (left.length !== right.length) return false;
  for (let index = 0; index < left.length; index += 1) {
    if (Math.abs((left[index] ?? 0) - (right[index] ?? 0)) > 0.0001) return false;
  }
  return true;
}

export function ResourcePlot({ values, domainMax, label, unit = "", locale = "en", tooltip = true, format, windowSize }: {
  values: readonly number[];
  domainMax: number;
  label: string;
  unit?: string;
  locale?: string;
  tooltip?: boolean;
  format?: ((value: number) => string) | undefined;
  windowSize?: number | undefined;
}) {
  const uid = `chart-${useId().replace(/[^a-zA-Z0-9_-]/g, "")}`;
  const svgRef = useRef<SVGSVGElement>(null);
  const frameRef = useRef<number | null>(null);
  const mountedRef = useRef(false);
  const displayRef = useRef<number[] | null>(null);
  const sourceRef = useRef<number[] | null>(null);
  const slideRef = useRef<{ from: number[]; to: number[]; started: number } | null>(null);
  const pendingRef = useRef<number[][]>([]);
  const displayMaxRef = useRef(domainMax);
  const targetRef = useRef<number[]>([]);
  const targetMaxRef = useRef(domainMax);
  const phaseRef = useRef(0);
  const ambientRef = useRef(false);
  const tooltipRef = useRef<HTMLDivElement>(null);
  const shell = useOptionalShell();
  const glassMode = shell?.glassActive === false ? "plain" : shell?.glassActive === true ? "glass" : undefined;
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const [circleScaleX, setCircleScaleX] = useState(1);
  const windowed = windowSize !== undefined;

  if (windowed) {
    if (sourceRef.current === null) sourceRef.current = values.slice();
  } else if (displayRef.current === null) {
    displayRef.current = resample(values, PLOT_RESOLUTION);
    targetRef.current = displayRef.current.slice();
    displayMaxRef.current = domainMax;
    targetMaxRef.current = domainMax;
  }
  const displayValues = displayRef.current;
  const currentSource = sourceRef.current ?? [];
  const displayMax = displayMaxRef.current;
  const waveAmplitude = tooltip ? LIQUID_WAVE : 0;
  const slide = slideRef.current;
  const renderNow = typeof performance !== "undefined" ? performance.now() : 0;
  const renderGeometry = windowed
    ? slide
      ? geometryWindowSlide(slide.from, slide.to[slide.to.length - 1] ?? 0, slide.to.length, displayMax, phaseRef.current, waveAmplitude, windowSize, Math.min(1, Math.max(0, (renderNow - slide.started) / SLIDE_MS)))
      : geometryWindow(currentSource, displayMax, phaseRef.current, waveAmplitude, windowSize)
    : geometryFor(displayValues ?? [], displayMax, phaseRef.current, waveAmplitude);
  const { line, area } = renderGeometry;

  const setPaths = (next: { line: string; area: string }) => {
    const svg = svgRef.current;
    if (!svg) return;
    svg.querySelectorAll<SVGPathElement>("[data-chart-area]").forEach((path) => path.setAttribute("d", next.area));
    svg.querySelectorAll<SVGPathElement>("[data-chart-line]").forEach((path) => path.setAttribute("d", next.line));
  };

  const paintPaths = () => {
    const now = typeof performance !== "undefined" ? performance.now() : 0;
    const wave = ambientRef.current ? LIQUID_WAVE : 0;
    if (windowed) {
      const currentSlide = slideRef.current;
      if (currentSlide) {
        const progress = Math.min(1, Math.max(0, (now - currentSlide.started) / SLIDE_MS));
        setPaths(geometryWindowSlide(currentSlide.from, currentSlide.to[currentSlide.to.length - 1] ?? 0, currentSlide.to.length, displayMaxRef.current, phaseRef.current, wave, windowSize, progress));
      } else {
        setPaths(geometryWindow(sourceRef.current ?? [], displayMaxRef.current, phaseRef.current, wave, windowSize));
      }
    } else if (displayRef.current) {
      setPaths(geometryFor(displayRef.current, displayMaxRef.current, phaseRef.current, wave));
    }
  };

  const startLoop = () => {
    if (frameRef.current !== null) return;
    let last = performance.now();
    const tick = (now: number) => {
      const dt = Math.min(0.05, Math.max(0.008, (now - last) / 1000));
      last = now;
      const factor = 1 - Math.exp(-dt * 7.5);
      const maxDelta = targetMaxRef.current - displayMaxRef.current;
      const maxEpsilon = Math.max(0.01, targetMaxRef.current * 0.0005);
      let moving = false;
      if (Math.abs(maxDelta) > maxEpsilon) {
        displayMaxRef.current += maxDelta * factor;
        moving = true;
      } else {
        displayMaxRef.current = targetMaxRef.current;
      }
      phaseRef.current = now / 1000;
      if (windowed) {
        const currentSlide = slideRef.current;
        if (currentSlide) {
          const progress = Math.min(1, Math.max(0, (now - currentSlide.started) / SLIDE_MS));
          const wave = ambientRef.current ? LIQUID_WAVE : 0;
          setPaths(geometryWindowSlide(currentSlide.from, currentSlide.to[currentSlide.to.length - 1] ?? 0, currentSlide.to.length, displayMaxRef.current, phaseRef.current, wave, windowSize, progress));
          if (progress >= 1) {
            sourceRef.current = currentSlide.to.slice();
            slideRef.current = null;
            const queue = pendingRef.current;
            while (queue.length) {
              const next = queue.shift()!;
              const previous = sourceRef.current;
              const appended = next.length === previous.length + 1 && nearlyEqual(next.slice(0, -1), previous);
              const shifted = next.length === previous.length && next.length > 1 && nearlyEqual(next.slice(0, -1), previous.slice(1));
              if (appended || shifted) {
                slideRef.current = { from: previous, to: next, started: now };
                moving = true;
                break;
              }
              sourceRef.current = next;
            }
            if (!slideRef.current) {
              setPaths(geometryWindow(sourceRef.current, displayMaxRef.current, phaseRef.current, wave, windowSize));
            }
          } else {
            moving = true;
          }
        } else {
          setPaths(geometryWindow(sourceRef.current ?? [], displayMaxRef.current, phaseRef.current, ambientRef.current ? LIQUID_WAVE : 0, windowSize));
        }
      } else if (displayRef.current) {
        const display = displayRef.current;
        const wanted = targetRef.current;
        const epsilon = Math.max(0.0005, targetMaxRef.current * 0.0004);
        for (let index = 0; index < display.length; index += 1) {
          const delta = (wanted[index] ?? 0) - (display[index] ?? 0);
          if (Math.abs(delta) > epsilon) {
            display[index] = (display[index] ?? 0) + delta * factor;
            moving = true;
          } else {
            display[index] = wanted[index] ?? 0;
          }
        }
        setPaths(geometryFor(display, displayMaxRef.current, phaseRef.current, ambientRef.current ? LIQUID_WAVE : 0));
      }
      frameRef.current = moving || ambientRef.current ? requestAnimationFrame(tick) : null;
    };
    frameRef.current = requestAnimationFrame(tick);
  };

  useEffect(() => {
    const svg = svgRef.current;
    const shellElement = svg?.closest(".shell");
    const reducedMotion = typeof window !== "undefined"
      && (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches || shellElement?.getAttribute("data-animations") === "off");
    ambientRef.current = tooltip && !reducedMotion;
    if (!mountedRef.current) {
      mountedRef.current = true;
      if (windowed) {
        sourceRef.current = values.slice();
        slideRef.current = null;
        displayMaxRef.current = domainMax;
        targetMaxRef.current = domainMax;
      } else {
        const target = resample(values, PLOT_RESOLUTION);
        displayRef.current = target.slice();
        targetRef.current = target;
        displayMaxRef.current = domainMax;
        targetMaxRef.current = domainMax;
      }
      paintPaths();
      if (!reducedMotion) startLoop();
      return;
    }
    if (windowed) {
      const next = values.slice();
      targetMaxRef.current = domainMax;
      if (reducedMotion) {
        if (frameRef.current !== null) { cancelAnimationFrame(frameRef.current); frameRef.current = null; }
        pendingRef.current = [];
        slideRef.current = null;
        sourceRef.current = next;
        displayMaxRef.current = domainMax;
        paintPaths();
        return;
      }
      if (slideRef.current) {
        pendingRef.current.push(next);
        startLoop();
        return;
      }
      const previous = sourceRef.current ?? [];
      const appended = next.length === previous.length + 1 && nearlyEqual(next.slice(0, -1), previous);
      const shifted = next.length === previous.length && next.length > 1 && nearlyEqual(next.slice(0, -1), previous.slice(1));
      if (appended || shifted) {
        slideRef.current = { from: previous, to: next, started: performance.now() };
        startLoop();
        return;
      }
      pendingRef.current = [];
      sourceRef.current = next;
      slideRef.current = null;
      paintPaths();
      startLoop();
      return;
    }
    const target = resample(values, PLOT_RESOLUTION);
    const nextMax = domainMax;
    const unchanged = targetMaxRef.current === nextMax && nearlyEqual(target, targetRef.current);
    targetRef.current = target;
    targetMaxRef.current = nextMax;
    if (unchanged) {
      if (!reducedMotion) startLoop();
      return;
    }
    if (reducedMotion) {
      if (frameRef.current !== null) { cancelAnimationFrame(frameRef.current); frameRef.current = null; }
      displayRef.current = target.slice();
      displayMaxRef.current = nextMax;
      paintPaths();
      return;
    }
    startLoop();
  }, [values, domainMax, tooltip, windowSize]);

  useEffect(() => () => {
    pendingRef.current = [];
    if (frameRef.current !== null) {
      cancelAnimationFrame(frameRef.current);
      frameRef.current = null;
    }
  }, []);

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const measure = () => {
      const rect = svg.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      const next = Number((rect.height * PLOT_WIDTH / (rect.width * PLOT_HEIGHT)).toFixed(3));
      if (Number.isFinite(next) && next > 0) setCircleScaleX((previous) => Math.abs(previous - next) > 0.01 ? next : previous);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(svg);
    return () => observer.disconnect();
  }, []);

  const safeMax = Math.max(1, displayMax);
  const activeIndex = hoverIndex !== null && hoverIndex >= 0 && hoverIndex < values.length ? hoverIndex : null;
  const windowSlots = windowSize ?? PLOT_RESOLUTION;
  const stepX = PLOT_WIDTH / Math.max(1, windowSlots - 1);
  const xFirst = windowed ? PLOT_WIDTH - Math.max(0, values.length - 1) * stepX : 0;
  const hoverRatio = activeIndex !== null
    ? values.length > 1 ? activeIndex / (values.length - 1) : 0.5
    : 0;
  const hoverDisplayIndex = Math.round(hoverRatio * (PLOT_RESOLUTION - 1));
  const hoverBase = activeIndex === null
    ? 0
    : windowed
      ? values[activeIndex] ?? 0
      : displayValues?.[hoverDisplayIndex] ?? 0;
  const hoverWaveIndex = windowed ? activeIndex ?? 0 : hoverDisplayIndex;
  const hoverCount = windowed ? values.length : PLOT_RESOLUTION;
  const hoverValue = hoverBase + waveOffset(hoverWaveIndex, phaseRef.current, waveAmplitude, safeMax, hoverCount);
  const hoverX = windowed && activeIndex !== null
    ? PLOT_WIDTH - (values.length - 1 - activeIndex) * stepX
    : hoverRatio * PLOT_WIDTH;
  const hoverPoint: readonly [number, number] | null = activeIndex !== null
    ? [hoverX, PLOT_HEIGHT - (Math.max(0, Math.min(safeMax, hoverValue)) / safeMax) * PLOT_HEIGHT]
    : null;
  const hoverPercent = (hoverX / PLOT_WIDTH) * 100;

  useEffect(() => {
    tooltipRef.current?.style.setProperty("--chart-hover-x", `${hoverPercent}%`);
  }, [hoverPercent, activeIndex]);

  const pickIndex = (event: { clientX: number; currentTarget: Element }) => {
    const rect = event.currentTarget.getBoundingClientRect();
    if (!rect.width || !values.length) return null;
    const pixelRatio = Math.max(0, Math.min(1, (event.clientX - rect.left) / rect.width));
    if (windowed) {
      if (values.length <= 1) return 0;
      const firstPixel = xFirst / PLOT_WIDTH;
      const span = 1 - firstPixel;
      if (span <= 0.0001) return values.length - 1;
      const ratio = Math.max(0, Math.min(1, (pixelRatio - firstPixel) / span));
      return Math.round(ratio * (values.length - 1));
    }
    return values.length <= 1 ? 0 : Math.round(pixelRatio * (values.length - 1));
  };

  const liquidId = `${uid}-liquid`;
  const deepId = `${uid}-deep`;
  const sheenId = `${uid}-sheen`;
  const depthId = `${uid}-depth`;
  const clipId = `${uid}-clip`;

  return <div className="activity-manager__plot" data-glass-mode={glassMode}>
    <svg
      ref={svgRef}
      className="activity-manager__chartSvg"
      viewBox={`0 0 ${PLOT_WIDTH} ${PLOT_HEIGHT}`}
      preserveAspectRatio="none"
      role="img"
      aria-label={label}
      onPointerMove={tooltip ? (event) => setHoverIndex(pickIndex(event)) : undefined}
      onPointerDown={tooltip ? (event) => setHoverIndex(pickIndex(event)) : undefined}
      onPointerLeave={tooltip ? () => setHoverIndex(null) : undefined}
      onPointerCancel={tooltip ? () => setHoverIndex(null) : undefined}
    >
      <defs>
        <linearGradient id={liquidId} className="activity-manager__liquid-gradient" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="currentColor" stopOpacity="1" />
          <stop offset="30%" stopColor="currentColor" stopOpacity="0.76" />
          <stop offset="66%" stopColor="currentColor" stopOpacity="0.40" />
          <stop offset="100%" stopColor="currentColor" stopOpacity="0.18" />
        </linearGradient>
        <linearGradient id={deepId} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="currentColor" stopOpacity="0.58" />
          <stop offset="100%" stopColor="currentColor" stopOpacity="0.08" />
        </linearGradient>
        <linearGradient id={sheenId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#fff" stopOpacity="0.20" />
          <stop offset="30%" stopColor="#fff" stopOpacity="0.05" />
          <stop offset="64%" stopColor="#fff" stopOpacity="0" />
          <stop offset="100%" stopColor="#fff" stopOpacity="0.10" />
        </linearGradient>
        <linearGradient id={depthId} x1="0" y1="0" x2="1" y2="0">
          <stop offset="0%" stopColor="#000" stopOpacity="0.22" />
          <stop offset="15%" stopColor="#000" stopOpacity="0" />
          <stop offset="85%" stopColor="#000" stopOpacity="0" />
          <stop offset="100%" stopColor="#000" stopOpacity="0.22" />
        </linearGradient>
        {area ? <clipPath id={clipId}><path data-chart-area d={area} /></clipPath> : null}
      </defs>
      {Array.from({ length: 5 }, (_, index) => index * PLOT_HEIGHT / 4).map((y) =>
        <line key={y} x1={0} x2={PLOT_WIDTH} y1={y} y2={y} className="activity-manager__chartGrid" />
      )}
      {Array.from({ length: 11 }, (_, index) => index * PLOT_WIDTH / 10).map((x) =>
        <line key={x} x1={x} x2={x} y1={0} y2={PLOT_HEIGHT} className="activity-manager__chartGrid" />
      )}
      {area ? <>
        <path data-chart-area d={area} fill="currentColor" className="activity-manager__chartLiquidHalo" />
        <path data-chart-area d={area} fill="currentColor" className="activity-manager__chartLiquidGlow" />
        <path data-chart-area d={area} fill={`url(#${deepId})`} className="activity-manager__chartLiquidBase" />
        <path data-chart-area d={area} fill={`url(#${liquidId})`} className="activity-manager__chartArea" />
        <path data-chart-area d={area} fill={`url(#${depthId})`} className="activity-manager__chartLiquidDepth" />
        <rect x={0} y={0} width={PLOT_WIDTH} height={PLOT_HEIGHT} fill={`url(#${sheenId})`} className="activity-manager__chartSheen" />
        <g clipPath={`url(#${clipId})`} aria-hidden="true">
          <ellipse className="activity-manager__chartCaustic is-1" cx={70} cy={82} rx={54} ry={15} />
          <ellipse className="activity-manager__chartCaustic is-2" cx={228} cy={100} rx={68} ry={13} />
          <ellipse className="activity-manager__chartCaustic is-3" cx={156} cy={64} rx={36} ry={9} />
          {[1, 2, 3, 4, 5, 6, 7].map((bubble) => <ellipse key={bubble}
            className={`activity-manager__chartBubble is-${bubble}`}
            cx={[36, 94, 148, 226, 276, 62, 194][bubble - 1]}
            cy={[115, 110, 116, 112, 115, 106, 113][bubble - 1]}
            rx={[2.0, 0.9, 2.3, 0.7, 1.4, 0.6, 1.0][bubble - 1]! * circleScaleX}
            ry={[2.0, 0.9, 2.3, 0.7, 1.4, 0.6, 1.0][bubble - 1]!}
          />)}
        </g>
        <path data-chart-line d={line} className="activity-manager__chartSurfaceShadow" vectorEffect="non-scaling-stroke" />
        <path data-chart-line d={line} className="activity-manager__chartLineGlow" vectorEffect="non-scaling-stroke" />
        <path data-chart-line d={line} className="activity-manager__chartRipple" vectorEffect="non-scaling-stroke" />
        <path data-chart-line d={line} className="activity-manager__chartLine" vectorEffect="non-scaling-stroke" />
        <path data-chart-line d={line} className="activity-manager__chartSurfaceGloss" vectorEffect="non-scaling-stroke" />
        <path data-chart-line d={line} className="activity-manager__chartMeniscus" vectorEffect="non-scaling-stroke" />
        {hoverPoint ? <g className="activity-manager__chartHover" aria-hidden="true">
          <line x1={hoverPoint[0]} x2={hoverPoint[0]} y1={0} y2={PLOT_HEIGHT} vectorEffect="non-scaling-stroke" />
          <ellipse cx={hoverPoint[0]} cy={hoverPoint[1]} rx={3.4 * circleScaleX} ry={3.4} />
          <ellipse cx={hoverPoint[0]} cy={hoverPoint[1]} rx={1.5 * circleScaleX} ry={1.5} className="activity-manager__chartHoverCore" />
        </g> : null}
      </> : null}
    </svg>
    {tooltip && activeIndex !== null ? <div ref={tooltipRef} className="activity-manager__chartTooltip" role="tooltip">
      <span>{label}</span>
      <strong>{format ? format(values[activeIndex]!) : `${formatNumber(locale, values[activeIndex]!)}${unit}`}</strong>
    </div> : null}
  </div>;
}

export function ResourceMetricCard({ id, label, value, unit, level, values, locale, compact = false, format, windowSize }: {
  id: string;
  label: string;
  value: number | null;
  unit: string;
  level: string;
  values: readonly (number | null)[];
  locale: string;
  compact?: boolean;
  format?: ((value: number) => string) | undefined;
  windowSize?: number | undefined;
}) {
  const numeric = numericValues(values);
  const max = domainMaxFor(id, numeric);
  const display = (entry: number) => format ? format(entry) : `${formatNumber(locale, entry)}${unit}`;
  return <article className={`activity-manager__metric is-${level}${compact ? " is-compact" : ""}`} data-metric={id}>
    <div className="activity-manager__metricTop">
      <span>{label}</span>
      <strong>{value === null ? "—" : display(value)}</strong>
    </div>
    <div className="activity-manager__metricBody">
      <div className="activity-manager__chartAxis activity-manager__chartAxis--vertical" aria-hidden="true">
        <span>{display(max)}</span>
        <span>{display(0)}</span>
      </div>
      <div className="activity-manager__chart">
        {numeric.length
          ? <ResourcePlot values={numeric} domainMax={max} label={label} unit={unit} locale={locale} format={format} windowSize={windowSize} />
          : <span className="activity-manager__chartEmpty">—</span>}
      </div>
    </div>
  </article>;
}
