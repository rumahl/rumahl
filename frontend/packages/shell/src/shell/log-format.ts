export type LogLevel = "debug" | "information" | "warning" | "error";

export interface LogParseOptions {
  stream?: "stdout" | "stderr";
  level?: LogLevel;
}

export interface ParsedLogLine {
  /** Cleaned message without terminal escapes or control bytes. */
  text: string;
  /** First meaningful line, used as the compact row summary. */
  summary: string;
  /** All cleaned lines (a multi-line journal message stays readable). */
  lines: string[];
  level: LogLevel;
  /** True when the line itself contained an explicit level token. */
  levelExplicit: boolean;
  /** Framework/module context such as `Api:RouterExplorer`. */
  context: string | null;
  /** Routine startup/route/module registration noise. */
  noise: boolean;
}

/** Removes ANSI CSI/OSC sequences and non-printable control characters. */
export function stripLogFormatting(value: string): string {
  let result = "";
  for (let index = 0; index < value.length; index += 1) {
    const code = value.charCodeAt(index);
    if (code === 27) {
      const next = value[index + 1];
      if (next === "[") {
        index += 2;
        while (index < value.length) {
          const current = value.charCodeAt(index);
          index += 1;
          if (current >= 0x40 && current <= 0x7e) break;
        }
        index -= 1;
        continue;
      }
      if (next === "]") {
        index += 2;
        while (index < value.length) {
          const current = value.charCodeAt(index);
          if (current === 7) break;
          if (current === 27 && value[index + 1] === "\\") {
            index += 1;
            break;
          }
          index += 1;
        }
        continue;
      }
      if (next !== undefined) index += 1;
      continue;
    }
    if (code === 13) continue;
    if (code < 32 && code !== 9 && code !== 10) continue;
    if (code === 127) continue;
    result += value[index];
  }
  return result;
}

function levelFromToken(token: string): LogLevel {
  const value = token.trim().toLowerCase();
  if (value === "error" || value === "err" || value === "fatal" || value === "critical" || value === "panic" || value === "severe") return "error";
  if (value === "warn" || value === "warning") return "warning";
  if (value === "debug" || value === "trace" || value === "verbose") return "debug";
  return "information";
}

function levelFromJson(value: unknown): LogLevel | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    if (value <= 20) return "debug";
    if (value <= 30) return "information";
    if (value <= 40) return "warning";
    return "error";
  }
  if (typeof value === "string" && value.trim()) return levelFromToken(value);
  return null;
}

function cleanContext(value: string | null | undefined): string | null {
  // eslint-disable-next-line no-control-regex -- strip terminal control characters from log context
  const trimmed = value?.replace(/[\u0000-\u001f\u007f]/g, "").trim();
  if (!trimmed) return null;
  return trimmed.length > 72 ? `${trimmed.slice(0, 69)}…` : trimmed;
}

function routineNoise(context: string | null, message: string): boolean {
  const text = message.trim();
  const ctx = context ?? "";
  if (/^Mapped \{/.test(text)) return true;
  if (/^\w+Controller \{/.test(text)) return true;
  if (/dependencies initialized$/i.test(text)) return true;
  if (/^\[ls\.io-init\]\s*done\.?$/i.test(text)) return true;
  if (/RouterExplorer|RoutesResolver|InstanceLoader/.test(ctx) && (
    /^Mapped \{/.test(text) || /Controller \{/.test(text) || /dependencies initialized/i.test(text)
  )) return true;
  if (/^Starting Nest application\.\.\.$/i.test(text)) return true;
  return false;
}

/**
 * Turns engine/container output into a structured, readable line. It handles
 * NestJS colored logs (Immich and others), pino-style JSON, Uvicorn/Python
 * prefixes and generic multi-line output.
 */
export function parseLogLine(raw: string, options: LogParseOptions = {}): ParsedLogLine {
  const cleaned = stripLogFormatting(raw).replace(/\r\n?/g, "\n").trimEnd();
  const initialLines = cleaned.split("\n").map((line) => line.replace(/\s+$/g, ""));
  const nonEmpty = initialLines.filter((line) => line.trim().length > 0);
  let text = nonEmpty.length ? nonEmpty.join("\n") : "";
  let context: string | null = null;
  let level = options.level ?? (options.stream === "stderr" ? "error" : "information");
  let levelExplicit = false;
  let message = text;

  if (text.trimStart().startsWith("{")) {
    try {
      const parsed = JSON.parse(text.trim()) as unknown;
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
        const record = parsed as Record<string, unknown>;
        const jsonMessage = typeof record.msg === "string" ? record.msg
          : typeof record.message === "string" ? record.message
          : null;
        if (jsonMessage !== null) {
          const jsonLevel = levelFromJson(record.level ?? record.severity);
          if (!options.level && jsonLevel) {
            level = jsonLevel;
            levelExplicit = true;
          }
          const rawContext = record.context ?? record.name ?? record.module ?? record.component;
          context = cleanContext(typeof rawContext === "string" ? rawContext : null);
          const source = typeof record.service === "string" ? record.service : null;
          if (source && !context) context = cleanContext(source);
          message = stripLogFormatting(jsonMessage).replace(/\r\n?/g, "\n").trimEnd();
          text = message;
        }
      }
    } catch {
      // Not valid JSON after all; keep the plain line.
    }
  }

  if (message.startsWith("[Nest]")) {
    const nest = /^\[Nest\]\s+\d+\s+-\s+(?:.*?\s+)?(LOG|ERROR|WARN|WARNING|DEBUG|VERBOSE|FATAL|INFO|TRACE)\s+\[([^\]]+)\]\s*([\s\S]*)$/.exec(message);
    if (nest) {
      const token = nest[1] ?? "LOG";
      const nestContext = nest[2] ?? null;
      const rest = nest[3] ?? "";
      if (!options.level) level = levelFromToken(token);
      levelExplicit = true;
      context = cleanContext(nestContext);
      message = rest.trim();
      text = message;
      const lines = message.split("\n");
      return {
        text,
        summary: lines.find((line) => line.trim().length > 0)?.trim() ?? text,
        lines: lines.filter((line, index) => index === 0 || line.length > 0),
        level,
        levelExplicit,
        context,
        noise: routineNoise(context, message),
      };
    }
  }

  const prefix = /^\[?(ERROR|ERR|FATAL|CRITICAL|PANIC|SEVERE|WARN|WARNING|INFO|INFORMATION|LOG|DEBUG|TRACE|VERBOSE)\]?\s*[:-]?\s+/i.exec(message);
  if (prefix && !options.level) {
    level = levelFromToken(prefix[1] ?? "INFO");
    levelExplicit = true;
    const rest = message.slice(prefix[0].length).trimStart();
    if (rest) text = rest;
  }

  const lines = text.split("\n");
  const summary = lines.find((line) => line.trim().length > 0)?.trim() ?? text;
  return {
    text,
    summary,
    lines: lines.length ? lines : [text],
    level,
    levelExplicit,
    context,
    noise: routineNoise(context, text),
  };
}

export function logLevelLabelKey(level: LogLevel): "recovery.level.information" | "recovery.level.warning" | "recovery.level.error" | "activityLogs.levelDebug" {
  if (level === "error") return "recovery.level.error";
  if (level === "warning") return "recovery.level.warning";
  if (level === "debug") return "activityLogs.levelDebug";
  return "recovery.level.information";
}
