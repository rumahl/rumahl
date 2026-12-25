import { describe, expect, test } from "vitest";
import { parseLogLine, stripLogFormatting } from "./log-format";

describe("log formatting", () => {
  test("strips terminal color codes and control bytes", () => {
    expect(stripLogFormatting("\u001b[32mready\u001b[39m\r\n")).toBe("ready\n");
  });

  test("parses NestJS lines into level, context and a clean message", () => {
    const parsed = parseLogLine("\u001b[32m[Nest] 194  - \u001b[39m12/25/2026, 7:36:41 PM \u001b[32m    LOG\u001b[39m \u001b[33m[Api:MachineLearningRepository]\u001b[39m Machine learning server became healthy\u001b[39m");
    expect(parsed.level).toBe("information");
    expect(parsed.context).toBe("Api:MachineLearningRepository");
    expect(parsed.summary).toBe("Machine learning server became healthy");
    expect(parsed.noise).toBe(false);
  });

  test("marks route and module bootstrap spam as routine noise", () => {
    const route = parseLogLine("[Nest] 194 - LOG [RouterExplorer] Mapped {/api/assets, POST} route");
    const modules = parseLogLine("[Nest] 225 - LOG [InstanceLoader] BullModule dependencies initialized");
    const started = parseLogLine("[Nest] 194 - LOG [NestApplication] Nest application successfully started");
    expect(route.noise).toBe(true);
    expect(modules.noise).toBe(true);
    expect(started.noise).toBe(false);
  });

  test("parses pino-style JSON and warning levels", () => {
    const parsed = parseLogLine(JSON.stringify({ level: 40, msg: "Slow query", module: "db" }));
    expect(parsed.level).toBe("warning");
    expect(parsed.context).toBe("db");
    expect(parsed.summary).toBe("Slow query");
  });

  test("keeps multi-line detail and maps stderr fallback without explicit level", () => {
    const parsed = parseLogLine("Connection failed\nretrying in 2s", { stream: "stderr" });
    expect(parsed.level).toBe("error");
    expect(parsed.lines).toHaveLength(2);
    expect(parsed.summary).toBe("Connection failed");
  });
});
