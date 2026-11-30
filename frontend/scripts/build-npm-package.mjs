#!/usr/bin/env node
/* global process */
// Builds one workspace package into ESM JavaScript + declarations.
//
// TypeScript keeps relative imports extensionless with `moduleResolution:
// Bundler`. Bundlers accept that, but Node ESM does not, so this script maps
// every relative specifier to the emitted `.js` or `/index.js` file. CSS files
// are copied next to the emitted components because their imports are part of
// the public package.
import { execFileSync } from "node:child_process";
import { cp, copyFile, mkdir, readFile, readdir, rm, writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import path from "node:path";

const packageRoot = path.resolve(process.argv[2] ?? ".");
const dist = path.join(packageRoot, "dist");
const source = path.join(packageRoot, "src");

await rm(dist, { recursive: true, force: true });
execFileSync("pnpm", ["exec", "tsc", "-p", "tsconfig.build.json"], {
  cwd: packageRoot,
  stdio: "inherit"
});

async function walk(directory, visit) {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) await walk(full, visit);
    else await visit(full);
  }
}

async function copyStyles() {
  if (!existsSync(source)) return;
  await walk(source, async (file) => {
    if (!file.endsWith(".css")) return;
    const target = path.join(dist, path.relative(source, file));
    await mkdir(path.dirname(target), { recursive: true });
    await copyFile(file, target);
  });
}

function resolveRelative(specifier, file) {
  if (!specifier.startsWith(".")) return specifier;
  if (/\.(?:js|mjs|cjs|css|json)$/.test(specifier)) return specifier;
  const base = path.resolve(path.dirname(file), specifier);
  if (existsSync(`${base}.js`)) return `${specifier}.js`;
  if (existsSync(path.join(base, "index.js"))) {
    return specifier.endsWith("/") ? `${specifier}index.js` : `${specifier}/index.js`;
  }
  // A declaration-only module may not have a JS file; keep it resolvable for
  // TypeScript consumers.
  if (existsSync(`${base}.d.ts`)) return `${specifier}.js`;
  if (existsSync(path.join(base, "index.d.ts"))) {
    return specifier.endsWith("/") ? `${specifier}index.js` : `${specifier}/index.js`;
  }
  return `${specifier}.js`;
}

async function rewriteImports() {
  await walk(dist, async (file) => {
    if (!file.endsWith(".js") && !file.endsWith(".d.ts")) return;
    const text = await readFile(file, "utf8");
    const next = text
      .replace(/(from\s+["'])(\.[^"']+)(["'])/g, (_, before, specifier, after) =>
        `${before}${resolveRelative(specifier, file)}${after}`)
      .replace(/(import\(\s*["'])(\.[^"']+)(["']\s*\))/g, (_, before, specifier, after) =>
        `${before}${resolveRelative(specifier, file)}${after}`);
    if (next !== text) await writeFile(file, next);
  });
}

await copyStyles();
await rewriteImports();
const entries = await readdir(dist, { withFileTypes: true });
if (entries.length === 0) throw new Error("build produced nothing");

const publish = path.join(packageRoot, "publish");

function mappedPath(value, declaration) {
  if (value.endsWith(".css")) {
    return value.replace("./src/", "./dist/");
  }
  const mapped = value
    .replace("./src/", "./dist/")
    .replace(/\.tsx?$/, declaration ? ".d.ts" : ".js");
  return mapped;
}

function mapExport(value, declaration = false) {
  if (typeof value === "string") return mappedPath(value, declaration);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value).map(([condition, target]) => [
        condition,
        mapExport(target, condition === "types" || declaration)
      ])
    );
  }
  return value;
}

async function stagePublishPackage() {
  await rm(publish, { recursive: true, force: true });
  await mkdir(publish, { recursive: true });
  await cp(dist, path.join(publish, "dist"), { recursive: true });
  for (const file of ["README.md", "LICENSE"]) {
    const from = path.join(packageRoot, file);
    if (existsSync(from)) await copyFile(from, path.join(publish, file));
  }

  const manifest = JSON.parse(await readFile(path.join(packageRoot, "package.json"), "utf8"));
  delete manifest.private;
  delete manifest.devDependencies;
  delete manifest.scripts;
  delete manifest.files;
  manifest.files = ["dist", "README.md", "LICENSE"];
  manifest.publishConfig = { access: "public" };
  manifest.engines = { node: ">=20" };

  const rootExport = manifest.exports?.["."] ?? "./src/index.ts";
  manifest.main = mapExport(rootExport);
  manifest.module = mapExport(rootExport);
  manifest.types = mapExport(rootExport, true);
  if (manifest.exports) manifest.exports = mapExport(manifest.exports);

  for (const [dependency, range] of Object.entries(manifest.dependencies ?? {})) {
    if (!range.startsWith("workspace:")) continue;
    const sibling = dependency.startsWith("@rumahl/")
      ? path.resolve(packageRoot, "..", dependency.slice("@rumahl/".length), "package.json")
      : null;
    if (!sibling || !existsSync(sibling)) {
      throw new Error(`cannot resolve workspace dependency ${dependency}`);
    }
    manifest.dependencies[dependency] = JSON.parse(await readFile(sibling, "utf8")).version;
  }

  await writeFile(path.join(publish, "package.json"), JSON.stringify(manifest, null, 2) + "\n");
}

await stagePublishPackage();
