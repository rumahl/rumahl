#!/usr/bin/env node
import console from "node:console";
import { setTimeout, clearTimeout, setInterval, clearInterval } from "node:timers";
import { spawn } from "node:child_process";
import { randomBytes, randomUUID, X509Certificate } from "node:crypto";
import { watch } from "node:fs";
import { chmod, lstat, mkdir, mkdtemp, open, readFile, readdir, rm, stat, writeFile } from "node:fs/promises";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import process from "node:process";
import { fileURLToPath, URL } from "node:url";
import { parseArgs } from "node:util";
import { setTimeout as delay } from "node:timers/promises";
import { startGateway } from "./gateway.js";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../../../..");
const { values } = parseArgs({ options: {
  "state-dir": { type: "string", default: join(repo, ".rumahl-dev") },
  port: { type: "string", default: "8443" },
  host: { type: "string", default: "127.0.0.1" },
  origin: { type: "string" },
  binary: { type: "string" },
  cert: { type: "string" }, key: { type: "string" },
  poll: { type: "boolean", default: false },
  "no-watch": { type: "boolean", default: false },
  help: { type: "boolean", default: false }
} });
if (values.help) {
  console.log(`rumahl developer server
Usage: pnpm --dir frontend dev [options]
  --port PORT       HTTPS port (default 8443; 0 selects a free port)
  --host HOST       Listen address (default 127.0.0.1; use 0.0.0.0 or a LAN IP)
  --origin URL      Public HTTPS origin when a proxy terminates TLS in front of --host
  --state-dir PATH  Separate persistent development state (default .rumahl-dev)
  --binary PATH     Use a compatible prebuilt platform binary; no Cargo required
  --cert PATH       Existing localhost TLS certificate (with --key PATH)
  --key PATH        Matching TLS private key
  --poll            Poll files for shared folders/WSL
  --no-watch        Disable Rust rebuilds (frontend HMR stays active)

Only the configured host is exposed. Production services and data are never used.
See docs/development.md for certificate trust and rumahl OS operation.`);
  process.exit(0);
}
const state = resolve(values["state-dir"]);
const port = Number(values.port);
const publicOrigin = values.origin ? new URL(values.origin) : null;
if (publicOrigin && (publicOrigin.protocol !== "https:" || publicOrigin.pathname !== "/")) {
  throw new Error("--origin must be a bare https origin such as https://host.example");
}
const children = new Set();
const watchers = [];
let platform;
let edge;
let runtime;
let ownsLock = false;
let stopping = false;
let timer;
let polling;
let env;
let binary;
let metadata;

async function command(executable, args, { capture = false, input, environment = process.env } = {}) {
  const child = spawn(executable, args, {
    cwd: repo, env: environment,
    stdio: [input === undefined ? "ignore" : "pipe", capture ? "pipe" : "inherit", "inherit"]
  });
  children.add(child);
  let output = "";
  child.stdout?.setEncoding("utf8");
  child.stdout?.on("data", (part) => { output += part; });
  if (input !== undefined) {
    child.stdin.on("error", () => {});
    child.stdin.end(input);
  }
  try {
    const code = await new Promise((resolve, reject) => {
      child.once("error", reject);
      child.once("exit", (code) => resolve(code));
    });
    if (code !== 0) throw new Error(`${executable} failed (${code ?? "signal"})`);
    return output;
  } finally { children.delete(child); }
}
async function stop(child) {
  if (!child || !child.pid || child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((resolve) => child.once("exit", resolve));
  child.kill("SIGTERM");
  const kill = setTimeout(() => child.kill("SIGKILL"), 5_000);
  try { await exited; } finally { clearTimeout(kill); children.delete(child); }
}
async function cleanup() {
  if (stopping) return;
  stopping = true;
  clearTimeout(timer);
  clearInterval(polling);
  for (const watcher of watchers) watcher.close();
  await Promise.all([...children].map(stop));
  await edge?.close();
  if (runtime) await rm(runtime, { recursive: true, force: true });
  if (ownsLock) await rm(join(state, "runner.lock"), { force: true });
}
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.once(signal, () => { void cleanup().then(() => process.exit(0)); });
}

async function prepareState() {
  await mkdir(state, { recursive: true, mode: 0o700 });
  const info = await lstat(state);
  if (!info.isDirectory() || info.isSymbolicLink() || (info.mode & 0o077) !== 0 || info.uid !== process.getuid()) {
    throw new Error("Development state must be an owned directory with mode 0700");
  }
  const marker = join(state, "development-state.json");
  try {
    if (JSON.parse(await readFile(marker, "utf8")).kind !== "rumahl-development-v1") throw new Error("Unrecognized development state");
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
    if ((await readdir(state)).length) throw new Error("Refusing to use a nonempty directory without a development marker", { cause: error });
    await writeFile(marker, JSON.stringify({ kind: "rumahl-development-v1" }), { mode: 0o600, flag: "wx" });
  }
  const lock = join(state, "runner.lock");
  let runningPid;
  try {
    const pid = Number(await readFile(lock, "utf8"));
    if (!Number.isSafeInteger(pid) || pid < 1) {
      throw new Error(`The developer-server lock at ${lock} is invalid. Check that no developer server is running, then remove the file manually.`);
    }
    try { process.kill(pid, 0); runningPid = pid; }
    catch (error) {
      if (error.code !== "ESRCH") throw error;
      await rm(lock);
    }
  } catch (error) { if (error.code !== "ENOENT") throw error; }
  if (runningPid !== undefined) {
    throw new Error(`A developer server is already running for this state directory (PID ${runningPid}). Stop it first with "kill ${runningPid}", or start another instance with a different --state-dir and --port. If PID ${runningPid} is not a developer server, remove ${lock} manually.`);
  }
  let handle;
  try { handle = await open(lock, "wx", 0o600); }
  catch (error) {
    if (error.code === "EEXIST") {
      throw new Error(`A developer server is already using ${state}. Stop it first or choose a different --state-dir.`, { cause: error });
    }
    throw error;
  }
  ownsLock = true;
  await handle.writeFile(String(process.pid));
  await handle.close();
  await mkdir(join(state, "data"), { mode: 0o700, recursive: true });
  await mkdir(join(state, "data", "system"), { mode: 0o700, recursive: true });
  runtime = await mkdtemp(join(tmpdir(), "rumahl-dev-"));
  await chmod(runtime, 0o700);
}
async function developerVmTarget(state) {
  const explicit = process.env.RUMAHL_VM_SSH?.trim();
  if (explicit) return explicit;
  try {
    const target = (await readFile(join(state, "vm-ssh"), "utf8")).trim();
    if (target) return target;
  } catch (error) {
    if (error.code !== "ENOENT") throw error;
  }
  return "";
}

async function tls() {
  if (Boolean(values.cert) !== Boolean(values.key)) throw new Error("Supply both --cert and --key");
  if (values.cert) {
    const certificate = new X509Certificate(await readFile(resolve(values.cert)));
    if (!certificate.checkHost("localhost") || !certificate.checkHost("00000000-0000-7000-8000-000000000000.apps.localhost")) {
      throw new Error("Development certificate must cover localhost and *.apps.localhost");
    }
    return { cert: resolve(values.cert), key: resolve(values.key) };
  }
  const directory = join(state, "tls");
  await mkdir(directory, { mode: 0o700, recursive: true });
  const cert = join(directory, "localhost.pem");
  const key = join(directory, "localhost-key.pem");
  const requiredAppHost = "00000000-0000-7000-8000-000000000000.apps.localhost";
  try {
    await stat(key);
    const certificate = new X509Certificate(await readFile(cert));
    const expiresAt = Date.parse(certificate.validTo);
    const expired = !Number.isFinite(expiresAt) || expiresAt <= Date.now();
    const expiringSoon = !expired && expiresAt - Date.now() < 7 * 24 * 60 * 60 * 1000;
    if (!certificate.checkHost(requiredAppHost) || (publicOrigin && !certificate.checkHost(publicOrigin.hostname)) || expired || expiringSoon) {
      console.log(expired
        ? "[tls] Renewing the expired developer certificate; trust the renewed public certificate."
        : expiringSoon
          ? "[tls] Renewing the generated developer certificate before it expires; trust the renewed public certificate."
          : "[tls] Updating the generated developer certificate for the configured hosts; trust the new public certificate.");
      throw Object.assign(new Error("certificate renewal needed"), { code: "ENOENT" });
    }
  }
  catch (error) {
    if (error.code !== "ENOENT") throw error;
    let keyExists = true;
    try { await stat(key); } catch (keyError) { if (keyError.code !== "ENOENT") throw keyError; keyExists = false; }
    const args = ["req", "-x509", "-sha256", "-days", "365",
      "-subj", "/CN=localhost", "-addext", `subjectAltName=DNS:localhost,DNS:*.apps.localhost${publicOrigin ? `,DNS:${publicOrigin.hostname}` : ""},IP:127.0.0.1,IP:::1,IP:${values.host}`,
      "-out", cert];
    if (keyExists) args.push("-key", key);
    else args.push("-newkey", "rsa:2048", "-nodes", "-keyout", key);
    await command("openssl", args, { capture: true });
    await chmod(key, 0o600);
  }
  return { cert, key };
}
async function build() {
  await command("cargo", ["build", "--locked", "-p", "rumahl-platform-service"]);
}
async function launchPlatform() {
  await stop(platform);
  await rm(join(runtime, "gateway.sock"), { force: true });
  const child = spawn(binary, ["serve"], { cwd: repo, env, stdio: ["ignore", "inherit", "inherit"] });
  platform = child;
  children.add(child);
  let failed;
  child.once("error", (error) => { failed = error; });
  child.once("exit", () => { children.delete(child); });
  for (let attempt = 0; attempt < 200; attempt += 1) {
    if (failed) throw failed;
    if (child.exitCode !== null || child.signalCode !== null) throw new Error("Platform exited during startup");
    try { await stat(join(runtime, "gateway.sock")); return; }
    catch (error) { if (error.code !== "ENOENT") throw error; }
    await delay(50);
  }
  throw new Error("Platform socket did not become ready");
}
/**
 * Moves documents from the superseded SQLite personal store into the account
 * home, once per start (idempotent): existing files are kept, files grants are
 * remapped and unresolvable ones drop. The platform must be running first so
 * the account homes are provisioned; the store itself is never modified.
 */
async function migrateFiles() {
  try {
    const report = await command(binary, ["migrate-files"], { environment: env, capture: true });
    console.log(`[files] ${report.trim()}`);
  } catch (error) {
    console.error(`[files] Store migration failed: ${error.message}`);
  }
}

async function provision() {
  const ready = join(state, "account-ready");
  try { await stat(ready); return; } catch (error) { if (error.code !== "ENOENT") throw error; }
  const file = join(state, "credentials.json");
  let credentials;
  try { credentials = JSON.parse(await readFile(file, "utf8")); }
  catch (error) {
    if (error.code !== "ENOENT") throw error;
    credentials = { username: "developer", password: randomBytes(32).toString("base64url") };
    await writeFile(file, JSON.stringify(credentials, null, 2) + "\n", { mode: 0o600, flag: "wx" });
  }
  await command(binary, ["provision-account", credentials.username, "Developer", "--password-stdin"],
    { input: credentials.password, environment: env, capture: true });
  await writeFile(ready, "1\n", { mode: 0o600 });
}
async function provisionRecoveryAuth() {
  const file = join(state, "recovery-auth.json");
  try { await stat(file); return; } catch (error) { if (error.code !== "ENOENT") throw error; }
  const password = (await command(binary, ["generate-recovery-password"], { environment: env, capture: true })).trim();
  if (!password) throw new Error("Recovery password generation returned no password");
  await writeFile(join(state, "recovery-password"), password + "\n", { mode: 0o600 });
  console.log(`RRE recovery password written to ${join(state, "recovery-password")}`);
}
function watchRust() {
  if (values.binary || values["no-watch"]) return;
  const roots = metadata.packages.filter((pkg) => metadata.workspace_members.includes(pkg.id)).map((pkg) => dirname(pkg.manifest_path));
  let building = false;
  let dirty = false;
  const rebuild = async () => {
    if (building || stopping) return;
    building = true;
    while (dirty && !stopping) {
      dirty = false;
      console.log("[rust] Building changes; the running platform remains available.");
      try {
        await build();
        if (stopping) break;
        await launchPlatform();
        edge.reload();
        console.log("[rust] Platform restarted; browser reloading.");
      } catch (error) {
        if (!stopping) console.error(`[rust] ${error.message}. Fix and save to retry.`);
      }
    }
    building = false;
  };
  const changed = () => {
    dirty = true;
    clearTimeout(timer);
    timer = setTimeout(() => { void rebuild(); }, 250);
  };
  const relevant = (name) => name.endsWith(".rs") || name.endsWith("Cargo.toml") || name.endsWith("Cargo.lock");
  if (values.poll) {
    let previous;
    let scanning = false;
    const snapshot = async (directory) => {
      const files = [];
      for (const entry of await readdir(directory, { withFileTypes: true })) {
        if (["target", ".git", "node_modules"].includes(entry.name)) continue;
        const path = join(directory, entry.name);
        if (entry.isDirectory()) files.push(...await snapshot(path));
        else if (entry.isFile() && relevant(path)) {
          const info = await stat(path);
          files.push(`${path}:${info.mtimeMs}:${info.size}`);
        }
      }
      return files;
    };
    polling = setInterval(async () => {
      if (scanning || stopping) return;
      scanning = true;
      try {
        const files = (await Promise.all(roots.map(snapshot))).flat();
        for (const name of ["Cargo.toml", "Cargo.lock"]) {
          const info = await stat(join(repo, name)); files.push(`${name}:${info.mtimeMs}:${info.size}`);
        }
        const next = files.sort().join("\n");
        if (previous !== undefined && next !== previous) changed();
        previous = next;
      } catch (error) { console.error(`[watch] ${error.message}`); }
      finally { scanning = false; }
    }, 1000);
  } else {
    for (const path of roots) watchers.push(watch(path, { recursive: true }, (_, name) => { if (name && relevant(String(name))) changed(); }));
    watchers.push(watch(repo, (_, name) => { if (["Cargo.toml", "Cargo.lock"].includes(String(name))) changed(); }));
  }
}

try {
  if (process.platform !== "linux") throw new Error("Use Linux or WSL2 for the Unix/Linux platform service");
  if (!Number.isInteger(port) || port < 0 || port > 65535) throw new Error("Invalid --port");
  await prepareState();
  const { cert, key } = await tls();
  if (values.binary) binary = resolve(values.binary);
  else {
    metadata = JSON.parse(await command("cargo", ["metadata", "--no-deps", "--format-version=1", "--locked"], { capture: true }));
    binary = join(metadata.target_directory, "debug/rumahl-platform-service");
    await build();
  }
  const buildId = `shell-dev-${randomUUID()}`;
  const buildFile = join(runtime, "build-id.json");
  await writeFile(buildFile, JSON.stringify({ shellBuildId: buildId }), { mode: 0o600 });
  const blocklist = join(state, "password-blocklist.txt");
  await writeFile(blocklist, "development-password-must-not-be-used\n", { mode: 0o600 });
  // A developer VM is opt-in: set RUMAHL_VM_SSH or write the target to
  // `<state>/vm-ssh`. With a VM the engine runs on the VM's Docker daemon and
  // the sandboxed vendor browsers start there; without one the local engine
  // can only stream a desktop.
  const vmSsh = await developerVmTarget(state);
  edge = await startGateway({ repo, runtime, state, cert, key, port, host: values.host, origin: publicOrigin?.origin, buildId, polling: values.poll });
  env = { ...process.env, RUMAHL_STATE_DIR: join(state, "data"), RUMAHL_PUBLIC_ORIGIN: edge.origin,
    RUMAHL_APP_HOST_SUFFIX: "apps.localhost", RUMAHL_APPS_ROOT: join(state, "data", "apps"),
    // The home is the source of truth for personal files; in development it
    // lives in the dev state so no host directory is ever touched.
    RUMAHL_HOME_ROOT: join(state, "home"),
    RUMAHL_SYSTEM_ROOT: join(state, "data", "system"),
    RUMAHL_CLIENT_BUILD: buildFile, RUMAHL_PASSWORD_BLOCKLIST: blocklist,
    RUMAHL_RECOVERY_AUTH_FILE: join(state, "recovery-auth.json"),
    RUMAHL_GATEWAY_SOCKET: join(runtime, "gateway.sock"), RUMAHL_GATEWAY_SOCKET_ACCESS: "owner",
    RUMAHL_SSR_SOCKET: join(runtime, "ssr.sock"), RUMAHL_SSR_SOCKET_ACCESS: "owner",
    // Store installs use the same signed-package path as production.
    // Development trust keys are generated in .rumahl-dev/keys; web apps never
    // contact the runtime supervisor.
    RUMAHL_RUNTIME_UID: String(process.getuid()),
    RUMAHL_RUNTIME_CONTROL_SOCKET: join(runtime, "control.sock"),
    RUMAHL_RUNTIME_SECRET_SOCKET: join(runtime, "secret.sock"),
    RUMAHL_RUNTIME_IMAGE_SOCKET: join(runtime, "image.sock"),
    RUMAHL_PACKAGE_TRUST_STORE: join(state, "keys", "trust-store.json"),
    RUMAHL_SYSTEM_TRUST_STORE: join(state, "keys", "system-trust-store.json"),
    RUMAHL_NATIVE_APP_ROOT: join(state, "data", "system-apps"),
    RUMAHL_UPSTREAM_INSTALLER: join(repo, "scripts", "upstream-rootfs.sh"),
    RUMAHL_STREAM_ENGINE: process.env.RUMAHL_STREAM_ENGINE ||
      (vmSsh ? join(repo, "scripts", "rumahl-vm-engine.sh") : join(state, "streaming-engine", "selkies")),
    RUMAHL_STREAM_RUNTIME_ROOT: join(runtime, "streaming"),
    RUMAHL_STREAM_STATE_ROOT: join(state, "streaming-state"),
    RUMAHL_STREAM_SESSION_COMMAND: process.env.RUMAHL_STREAM_SESSION_COMMAND || join(state, "streaming-engine", "selkies-desktop"),
    RUMAHL_STREAM_WAYLAND: "true",
    ...(vmSsh ? {
      RUMAHL_VM_SSH: vmSsh,
      RUMAHL_VM_KEY: process.env.RUMAHL_VM_KEY || join(homedir(), ".ssh", "rumahl-vm"),
      RUMAHL_TERMINAL_IMAGE: process.env.RUMAHL_TERMINAL_IMAGE ?? process.env.RUMAHL_VM_IMAGE ?? "rumahl/streaming-engine:dev",
      RUMAHL_TERMINAL_DOCKER: process.env.RUMAHL_TERMINAL_DOCKER || join(repo, "scripts", "rumahl-vm-terminal-docker.sh"),
      // The VM adapter runs the guest compositor on sway's first free socket,
      // usually wayland-2 beside the engine's own wayland-1. Capture must follow
      // that compositor instead of the engine's internal desktop capture.
      RUMAHL_STREAM_HOST_DISPLAY: process.env.RUMAHL_STREAM_HOST_DISPLAY || "wayland-2",
      // The adapter owns coTURN on the VM; a local relay would be unreachable.
      RUMAHL_STREAM_TURN: process.env.RUMAHL_STREAM_TURN || "adapter",
      // WebRTC needs the VM's real interfaces; Docker's bridge hides them.
      RUMAHL_VM_NETWORK: process.env.RUMAHL_VM_NETWORK || "host"
    } : {}),
    RUMAHL_FILE_ENCRYPTION: "off",
    RUMAHL_TPM2_EXECUTABLE: "/bin/true",
    RUMAHL_SECRET_KEY_ID: "dev-root",
    RUMAHL_SECRET_KEY_OBJECT: join(runtime, "root.ctx") };
  if (vmSsh) {
    const homeSync = spawn(join(repo, "scripts", "dev-stream-home-sync.sh"), [], {
      cwd: repo, env, stdio: ["ignore", "inherit", "inherit"]
    });
    children.add(homeSync);
    homeSync.once("exit", () => { children.delete(homeSync); });
  }
  await provision();
  await provisionRecoveryAuth();
  await launchPlatform();
  await migrateFiles();
  watchRust();
  await writeFile(join(state, "server.json"), JSON.stringify({ origin: edge.origin, certificate: cert, buildId }), { mode: 0o600 });
  console.log(`\nrumahl developer server: ${edge.origin}\nLogin: developer\nPassword: ${join(state, "credentials.json")}\nRRE password: ${join(state, "recovery-password")}\nTLS trust certificate: ${cert}\nReact/CSS: hot reload. Rust: ${values.binary || values["no-watch"] ? "manual binary restart" : "automatic rebuild/restart"}.\nCtrl+C stops the server; accounts and sessions are preserved.\n`);
} catch (error) {
  console.error(`Developer server: ${error.message}`);
  await cleanup();
  process.exitCode = 1;
}
