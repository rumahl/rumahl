import type { AuditEvent, ProcessInfo, RecoveryComponent, Sensors } from "../apps/recovery-client";
import type { DiskDevice, StorageDetail, SystemInfoData, SystemLevel, SystemStorage } from "../system-info";
import { SHELL_VERSION } from "../version";

const GIB = 1024 ** 3;
const MIB = 1024 ** 2;
const BASE_UPTIME_SECONDS = 3 * 86_400 + 4 * 3_600 + 12 * 60;
const TOTAL_STORAGE = 64 * GIB;
const BASE_STORAGE_USED = 23.4 * GIB;
const MEMORY_TOTAL = 16 * GIB;
const BASE_NETWORK_RX = 4_812_345_678;
const BASE_NETWORK_TX = 934_567_890;

const LEVEL_RANK: Readonly<Record<SystemLevel, number>> = {
  information: 0,
  warning: 1,
  error: 2
};

function wave(seconds: number, periodSeconds: number, phase = 0): number {
  return Math.sin((seconds / periodSeconds) * Math.PI * 2 + phase);
}

function clamp(value: number, minimum: number, maximum: number): number {
  return Math.min(maximum, Math.max(minimum, value));
}

function round(value: number, digits = 1): number {
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

function levelFor(value: number, warning: number, error: number): SystemLevel {
  return value >= error ? "error" : value >= warning ? "warning" : "information";
}

function highestLevel(levels: readonly SystemLevel[]): SystemLevel {
  return levels.reduce<SystemLevel>((highest, level) =>
    LEVEL_RANK[level] > LEVEL_RANK[highest] ? level : highest, "information");
}

function diskDevices(root: SystemStorage): DiskDevice[] {
  return [
    {
      name: "sda",
      kind: "disk",
      size: 512 * GIB,
      mount: null,
      fstype: null,
      model: "Demo SSD 512 GB",
      percent: null,
      level: "information"
    },
    {
      name: "sda1",
      parent: "sda",
      kind: "part",
      size: 510 * GIB,
      mount: "/",
      fstype: "ext4",
      model: null,
      percent: root.percent,
      level: root.level
    }
  ];
}

/**
 * Deterministic, time-based demo telemetry. Every value changes smoothly as
 * time advances so charts, CPU load and network rates behave like a real
 * device without contacting a backend.
 */
export class DemoTelemetry {
  private readonly bootAt: number;

  constructor(now = Date.now()) {
    this.bootAt = now - BASE_UPTIME_SECONDS * 1000;
  }

  private uptime(now: number): number {
    return Math.max(0, (now - this.bootAt) / 1000);
  }

  sensors(now = Date.now()): Sensors {
    const uptime = this.uptime(now);
    const t = now / 1000;
    const coreUsage = Array.from({ length: 8 }, (_, index) => {
      const slow = 8 * wave(t, 43 + index * 6.5, index * 0.8);
      const fast = 4 * wave(t, 5.3 + index * 0.37, index * 1.7);
      const burst = index === 2 || index === 5 ? 11 * Math.max(0, wave(t, 17 + index, index)) : 0;
      return round(clamp(15 + index * 1.3 + slow + fast + burst, 1, 96));
    });
    const cpu = round(coreUsage.reduce((sum, value) => sum + value, 0) / coreUsage.length);
    const memory = round(clamp(38.2 + 2.2 * wave(t, 47, 0.6) + 0.9 * wave(t, 13, 2.1), 12, 96));
    const temperature = round(clamp(43.5 + cpu * 0.18 + 1.6 * wave(t, 31, 1.2), 30, 95));
    const metrics = [
      { id: "cpu", label: "CPU load", value: cpu, unit: "%", level: levelFor(cpu, 70, 85) },
      { id: "memory", label: "Memory", value: memory, unit: "%", level: levelFor(memory, 80, 90) },
      { id: "temperature", label: "Temperature", value: temperature, unit: "°C", level: levelFor(temperature, 70, 80) }
    ];
    const rxRate = Math.max(0, round(185_000 + 120_000 * wave(t, 17, 0.4) + 55_000 * wave(t, 5.3, 1.2)));
    const txRate = Math.max(0, round(72_000 + 48_000 * wave(t, 19, 2.2) + 22_000 * wave(t, 4.7, 0.3)));
    const readRate = Math.max(0, round(1_200_000 + 900_000 * wave(t, 23, 0.8) + 280_000 * wave(t, 6.1, 0.2)));
    const writeRate = Math.max(0, round(640_000 + 420_000 * wave(t, 29, 1.9) + 150_000 * wave(t, 7.4, 0.9)));
    return {
      sensorsVersion: 1,
      host: "rumahl-demo",
      uptime: round(uptime),
      cores: coreUsage.length,
      level: highestLevel(metrics.map((metric) => metric.level)),
      at: Math.floor(now / 1000),
      metrics,
      coreUsage,
      network: {
        rxBytesPerSec: rxRate,
        txBytesPerSec: txRate,
        rxBytesTotal: BASE_NETWORK_RX + Math.floor(uptime * 94_000),
        txBytesTotal: BASE_NETWORK_TX + Math.floor(uptime * 31_000)
      },
      disk: {
        readBytesPerSec: readRate,
        writeBytesPerSec: writeRate,
        activePercent: round(clamp(3 + 2.6 * wave(t, 21, 0.5) + 1.2 * wave(t, 5.8, 1.3), 0, 100))
      }
    };
  }

  storage(now = Date.now()): SystemStorage {
    const t = now / 1000;
    const used = Math.round(BASE_STORAGE_USED + wave(t, 900, 0.4) * 24 * MIB);
    const percent = round((used / TOTAL_STORAGE) * 100);
    return {
      mount: "/",
      total: TOTAL_STORAGE,
      used,
      available: TOTAL_STORAGE - used,
      percent,
      level: levelFor(percent, 90, 95)
    };
  }

  storageDetail(files: readonly { directory: boolean; size: number }[], now = Date.now()): StorageDetail {
    const root = this.storage(now);
    const t = now / 1000;
    const fileBytes = files.reduce((sum, file) => sum + (file.directory ? 0 : file.size), 0);
    const personalUsed = Math.round((1.25 + 0.015 * wave(t, 700)) * GIB + fileBytes);
    return {
      storageInfoVersion: 1,
      at: Math.floor(now / 1000),
      root,
      disks: diskDevices(root),
      personal: { usedBytes: personalUsed, quotaBytes: 4 * GIB },
      apps: [],
      appQuotaBytes: 256 * MIB
    };
  }

  systemInfo(now = Date.now()): SystemInfoData {
    const sensors = this.sensors(now);
    const root = this.storage(now);
    const memoryPercent = sensors.metrics.find((metric) => metric.id === "memory")?.value ?? 0;
    const network = sensors.network;
    return {
      systemInfoVersion: 1,
      at: sensors.at,
      hardware: {
        sensors,
        cpuModel: "rumahl Demo Processor (8 cores)",
        memoryTotal: MEMORY_TOTAL,
        memoryUsed: Math.round((MEMORY_TOTAL * memoryPercent) / 100),
        swapTotal: 4 * GIB,
        swapUsed: 312 * MIB,
        disks: diskDevices(root)
      },
      system: {
        network: {
          hostname: "rumahl-demo",
          interfaces: [{
            name: "eth0",
            state: "up",
            mac: "02:00:00:00:00:01",
            addresses: ["192.168.1.20/24", "fe80::200:ff:fe00:1/64"],
            kind: "ethernet",
            mtu: 1500,
            speedMbps: 1000,
            rxBytes: network?.rxBytesTotal ?? BASE_NETWORK_RX,
            txBytes: network?.txBytesTotal ?? BASE_NETWORK_TX
          }],
          gateway: "192.168.1.1",
          dns: ["1.1.1.1", "9.9.9.9"],
          dnsSearch: ["home.arpa"],
          level: "information"
        },
        storage: root,
        os: {
          version: SHELL_VERSION,
          osRelease: {
            NAME: "rumahl OS",
            VERSION: SHELL_VERSION,
            VERSION_ID: SHELL_VERSION,
            PRETTY_NAME: `rumahl OS ${SHELL_VERSION}`
          },
          build: "demo-build",
          kernel: "6.12.0-rumahl-demo"
        }
      }
    };
  }

  components(now = Date.now()): readonly RecoveryComponent[] {
    const sensors = this.sensors(now);
    const cpu = sensors.metrics.find((metric) => metric.id === "cpu")?.value ?? 18;
    const memory = sensors.metrics.find((metric) => metric.id === "memory")?.value ?? 38;
    const usage = (cpuShare: number, memoryShare: number) => ({
      cpuPercent: round(cpu * cpuShare),
      memoryBytes: Math.round((MEMORY_TOTAL * memory / 100) * memoryShare)
    });
    const component = (id: string, kind: string, cpuShare: number, memoryShare: number, core = true): RecoveryComponent => ({
      id,
      kind,
      state: "running",
      restartable: false,
      ...(core ? { core: true } : {}),
      usage: usage(cpuShare, memoryShare)
    });
    return [
      component("shell", "client", 0.14, 0.05),
      component("platform", "service", 0.34, 0.03),
      component("renderer", "service", 0.22, 0.065),
      component("audit", "store", 0.02, 0.004),
      component("apps", "supervisor", 0.05, 0.012),
      component("monitor", "monitor", 0.07, 0.012),
      component("diagnostics", "diagnostics", 0.03, 0.007),
      component("accounts", "service", 0.035, 0.008),
      component("updates", "service", 0.025, 0.005, false)
    ];
  }

  processes(now = Date.now()): readonly ProcessInfo[] {
    const t = now / 1000;
    const sensors = this.sensors(now);
    const cpu = sensors.metrics.find((metric) => metric.id === "cpu")?.value ?? 18;
    const memoryPercent = sensors.metrics.find((metric) => metric.id === "memory")?.value ?? 38;
    const usedMemory = MEMORY_TOTAL * (memoryPercent / 100);
    const network = sensors.network;
    const totalRate = (network?.rxBytesPerSec ?? 0) + (network?.txBytesPerSec ?? 0);
    const process = (
      pid: number,
      ppid: number,
      name: string,
      displayName: string,
      command: string,
      user: string,
      options: {
        protected?: boolean;
        cpu?: number;
        memoryShare?: number;
        threads?: number;
        networkShare?: number;
        state?: string;
        memoryBytes?: number;
      } = {}
    ): ProcessInfo => ({
      pid,
      ppid,
      name,
      displayName,
      command,
      user,
      state: options.state ?? "S",
      cpuPercent: round(clamp(options.cpu ?? 0.4, 0, 100)),
      memoryBytes: options.memoryBytes ?? Math.round((options.memoryShare ?? 0.001) * usedMemory),
      threads: options.threads ?? 1,
      networkBytesPerSec: options.networkShare === undefined ? null : Math.max(0, Math.round(totalRate * options.networkShare)),
      protected: options.protected === true
    });
    return [
      process(1, 0, "systemd", "systemd", "/sbin/init", "root", { protected: true, cpu: 0.1, memoryShare: 0.003, threads: 1 }),
      process(142, 1, "systemd-journal", "systemd-journald", "/lib/systemd/systemd-journald", "root", { protected: true, cpu: 0.2, memoryShare: 0.01, threads: 4 }),
      process(238, 1, "systemd-udevd", "systemd-udevd", "/lib/systemd/systemd-udevd", "root", { protected: true, cpu: 0.1, memoryShare: 0.004, threads: 2 }),
      process(301, 1, "systemd-network", "systemd-networkd", "/lib/systemd/systemd-networkd", "systemd-network", { protected: true, cpu: 0.1, memoryShare: 0.003, threads: 2 }),
      process(412, 1, "nginx", "nginx", "nginx: master process /usr/sbin/nginx", "root", { protected: true, cpu: 0.3, memoryShare: 0.004, threads: 2, networkShare: 0.04 }),
      process(421, 412, "nginx", "nginx worker", "nginx: worker process", "www-data", { protected: true, cpu: 0.6, memoryShare: 0.008, threads: 3, networkShare: 0.12 }),
      process(508, 1, "rumahl-platform-service", "rumahl Platform", "/usr/bin/rumahl-platform-service serve", "rumahl", { protected: true, cpu: cpu * 0.34, memoryShare: 0.035, threads: 18, networkShare: 0.18 }),
      process(566, 1, "node", "rumahl Display Engine", "node /usr/share/rumahl/frontend/packages/ssr/server.js", "rumahl", { protected: true, cpu: cpu * 0.22, memoryShare: 0.07, threads: 14, networkShare: 0.28 }),
      process(604, 1, "rumahl-host-config", "rumahl Host Service", "/usr/libexec/rumahl-host-config", "root", { protected: true, cpu: 0.4, memoryShare: 0.01, threads: 5 }),
      process(642, 1, "rumahl-recovery", "rumahl Recovery", "/usr/libexec/rumahl-recovery", "root", { protected: true, cpu: 0.3, memoryShare: 0.008, threads: 4 }),
      process(681, 1, "rumahl-update", "rumahl Update Service", "/usr/libexec/rumahl-system-update", "rumahl", { protected: true, cpu: 0.2, memoryShare: 0.006, threads: 3 }),
      process(714, 1, "rumahl-runtime-supervisor", "rumahl App Supervisor", "/usr/libexec/rumahl-runtime-supervisor", "rumahl", { protected: true, cpu: 0.5, memoryShare: 0.012, threads: 6 }),
      process(842, 1, "dbus-daemon", "dbus-daemon", "/usr/bin/dbus-daemon --system", "messagebus", { protected: true, cpu: 0.1, memoryShare: 0.004, threads: 1 }),
      process(1102, 1, "sshd", "sshd", "sshd: /usr/sbin/sshd -D", "root", { protected: true, cpu: 0.1, memoryShare: 0.006, threads: 1 }),
      process(1410, 1, "rumahl-shell", "rumahl OS", "rumahl-shell --profile demo", "demo", { cpu: 9 + 4 * wave(t, 13, 0.2) + 2 * wave(t, 4.1, 1.1), memoryShare: 0.16, threads: 24, networkShare: 0.25 }),
      process(1480, 1410, "files", "Files", "rumahl-app files", "demo", { cpu: 1.2 + 0.8 * wave(t, 11, 1.4), memoryShare: 0.04, threads: 8, networkShare: 0.06 }),
      process(1522, 1410, "editor", "Text Editor", "rumahl-app editor", "demo", { cpu: 0.8 + 0.5 * wave(t, 15, 2.2), memoryShare: 0.03, threads: 6 }),
      process(1604, 1, "kworker/0:1", "kworker/0:1", "[kworker/0:1]", "root", { protected: true, cpu: 0.2, memoryShare: 0.0005, threads: 1 })
    ];
  }

  journal(url: URL, now = Date.now()): { journalVersion: number; entries: readonly Record<string, unknown>[]; nextCursor: string | null } {
    const channel = url.searchParams.get("channel") === "containers" ? "containers" : "system";
    if (channel === "containers") return { journalVersion: 1, entries: [], nextCursor: null };
    const level = url.searchParams.get("level");
    const priorityRanges: Record<string, readonly [number, number]> = {
      error: [0, 3],
      warning: [4, 4],
      information: [5, 7]
    };
    const range = level && level in priorityRanges ? priorityRanges[level] : null;
    const base = Math.floor(now / 1000) * 1000;
    const rows: readonly { offset: number; source: string; message: string; priority: number; diagnostics?: Record<string, string> }[] = [
      { offset: 9, source: "rumahl-platform.service", message: "rumahl platform: sensor sample updated (cpu 18%, memory 38%)", priority: 6 },
      { offset: 24, source: "rumahl-platform.service", message: "rumahl platform: gateway listening on /run/rumahl-platform/gateway.sock", priority: 6 },
      { offset: 48, source: "rumahl-host-config.service", message: "rumahl host service: network state refreshed", priority: 6 },
      { offset: 73, source: "rumahl-recovery.service", message: "rumahl recovery: health check complete", priority: 6 },
      { offset: 115, source: "nginx.service", message: "nginx: configuration reloaded cleanly", priority: 6 },
      { offset: 162, source: "rumahl-update.service", message: "rumahl update: no updates available in the demo channel", priority: 4 },
      { offset: 228, source: "rumahl-platform.service", message: "rumahl platform: browser session refreshed", priority: 6 },
      { offset: 301, source: "systemd", message: "Started rumahl-platform.service - rumahl Platform Service.", priority: 6 },
      { offset: 360, source: "rumahl-platform.service", message: "rumahl platform: demo fixtures loaded", priority: 6 },
      { offset: 480, source: "nginx.service", message: "nginx: worker process started", priority: 6 },
      { offset: 610, source: "systemd", message: "Reached target Multi-User System.", priority: 6 },
      { offset: 740, source: "kernel", message: "rumahl-demo kernel 6.12.0 ready", priority: 6 }
    ];
    const entries = rows
      .filter((row) => !range || (row.priority >= range[0] && row.priority <= range[1]))
      .map((row, index) => ({
        cursor: `demo-system-${index + 1}`,
        at: base - row.offset * 1000,
        source: row.source,
        message: row.message,
        priority: row.priority,
        ...(row.diagnostics ? { diagnostics: row.diagnostics } : {})
      }));
    const cursor = url.searchParams.get("cursor");
    let page = entries;
    if (cursor) {
      const position = entries.findIndex((entry) => entry.cursor === cursor);
      if (position >= 0) page = entries.slice(position + 1);
      else page = [];
    }
    const around = Number(url.searchParams.get("around"));
    if (url.searchParams.has("around") && Number.isFinite(around)) {
      page = page.filter((entry) => Math.abs(entry.at - around) <= 120_000);
    }
    return { journalVersion: 1, entries: page.slice(0, 100), nextCursor: null };
  }

  health(now = Date.now(), lastAuditSequence = 0): Record<string, unknown> {
    const sensors = this.sensors(now);
    return {
      recoveryVersion: 1,
      ok: sensors.level === "information",
      level: sensors.level,
      now: Math.floor(now / 1000),
      lastAuditSequence,
      checks: [
        { id: "platform", state: "ok" },
        { id: "renderer", state: "ok" },
        { id: "audit", state: "ok" },
        { id: "apps", state: "ok" },
        { id: "sensors", state: sensors.level }
      ],
      mode: "live",
      bootRecovery: false,
      emergency: false
    };
  }
}

/** Seed a realistic, deterministic audit trail for the demo backend. */
export function seedAuditEvents(nowSeconds = Math.floor(Date.now() / 1000)): AuditEvent[] {
  const templates: readonly {
    offset: number;
    actor: string;
    action: string;
    outcome: AuditEvent["outcome"];
    target: string | null;
  }[] = [
    { offset: 12, actor: "user:demo", action: "activity", outcome: "success", target: "navigate /app/files" },
    { offset: 42, actor: "user:demo", action: "activity", outcome: "success", target: "navigate /settings/system/hardware" },
    { offset: 85, actor: "os", action: "service-started", outcome: "success", target: "rumahl-platform" },
    { offset: 140, actor: "user:demo", action: "sign-in", outcome: "success", target: null },
    { offset: 210, actor: "os", action: "system-started", outcome: "success", target: "platform" },
    { offset: 290, actor: "user:demo", action: "os-mode-changed", outcome: "success", target: "advanced" },
    { offset: 420, actor: "user:demo", action: "activity", outcome: "success", target: "mode desktop" },
    { offset: 600, actor: "system", action: "service-started", outcome: "success", target: "rumahl-renderer" },
    { offset: 750, actor: "user:demo", action: "activity", outcome: "success", target: "navigate /app/store" },
    { offset: 920, actor: "os", action: "activity", outcome: "success", target: "theme install com.example.meridian" },
    { offset: 1_200, actor: "user:demo", action: "activity", outcome: "success", target: "navigate /settings/system/storage" },
    { offset: 1_500, actor: "os", action: "self-heal", outcome: "success", target: "always-on services" },
    { offset: 1_800, actor: "service:monitor", action: "maintenance", outcome: "success", target: "sensor recovered" },
    { offset: 2_100, actor: "os", action: "service-started", outcome: "success", target: "rumahl-recovery" },
    { offset: 2_700, actor: "user:demo", action: "activity", outcome: "success", target: "navigate /settings/display" },
    { offset: 3_600, actor: "os", action: "system-started", outcome: "success", target: "platform" }
  ];
  return templates.map((template, index) => ({
    sequence: templates.length - index,
    at: nowSeconds - template.offset,
    actor: template.actor,
    action: template.action,
    outcome: template.outcome,
    target: template.target
  }));
}
