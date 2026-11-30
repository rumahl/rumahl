#!/usr/bin/env node
/* global process, console */
// Builds the public app-facing packages and publishes their staged tarball
// directories to npm. Requires an npm login/token with publish rights for the
// @rumahl scope. Use `--dry-run` to build and print the exact publish targets
// without contacting the registry.
import { execFileSync } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const frontend = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const packages = ["contracts", "bridge-client", "ui"];
const dryRun = process.argv.includes("--dry-run");
const environment = { ...process.env };
let temporary = null;

if (process.env.NPM_TOKEN) {
  temporary = await mkdtemp(path.join(os.tmpdir(), "rumahl-npm-"));
  const npmrc = path.join(temporary, ".npmrc");
  await writeFile(
    npmrc,
    "//registry.npmjs.org/:_authToken=${NPM_TOKEN}\n",
    { mode: 0o600 }
  );
  environment.NPM_CONFIG_USERCONFIG = npmrc;
}

try {
  if (!dryRun) {
    execFileSync("npm", ["whoami"], { cwd: frontend, env: environment, stdio: "inherit" });
  }
  for (const name of packages) {
    const packageRoot = path.join(frontend, "packages", name);
    console.log(`\n=== @rumahl/${name}`);
    execFileSync("pnpm", ["--filter", `@rumahl/${name}`, "build"], {
      cwd: frontend,
      stdio: "inherit"
    });
    const arguments_ = [
      "publish",
      path.join(packageRoot, "publish"),
      "--access",
      "public",
      "--tag",
      "latest"
    ];
    if (dryRun) arguments_.push("--dry-run");
    execFileSync("npm", arguments_, { cwd: frontend, env: environment, stdio: "inherit" });
  }
} finally {
  if (temporary) await rm(temporary, { recursive: true, force: true });
}
