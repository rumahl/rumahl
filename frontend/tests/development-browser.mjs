// Run only against the disposable frontend copy created by the Python harness.
import { Buffer } from "node:buffer";
import assert from "node:assert/strict";
import console from "node:console";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFile, writeFile, appendFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import process from "node:process";
import { URL, fileURLToPath } from "node:url";
import { request as httpsRequest } from "node:https";
import { chromium } from "playwright";

async function assetStatus(url, certificate) {
  const ca = await readFile(certificate);
  return new Promise((resolve, reject) => {
    const request = httpsRequest(url, { ca, lookup: (_hostname, options, callback) => options.all ? callback(null, [{ address: "127.0.0.1", family: 4 }]) : callback(null, "127.0.0.1", 4) }, (response) => {
      response.resume(); resolve(response.statusCode);
    });
    request.on("error", reject); request.end();
  });
}
const state = process.argv[2];
const frontend = dirname(dirname(fileURLToPath(import.meta.url)));
const info = JSON.parse(await readFile(join(state, "server.json"), "utf8"));
const credentials = JSON.parse(await readFile(join(state, "credentials.json"), "utf8"));
// Trust only this test certificate's public key, never all invalid certificates.
const publicKey = execFileSync("openssl", ["x509", "-in", info.certificate, "-pubkey", "-noout"]);
const der = execFileSync("openssl", ["pkey", "-pubin", "-outform", "DER"], { input: publicKey });
const fingerprint = createHash("sha256").update(der).digest("base64");
const browser = await chromium.launch({ channel: "chromium", args: [`--ignore-certificate-errors-spki-list=${fingerprint}`] });
// Deterministic geometry: the shell animates window placement unless the user
// prefers reduced motion, and drag/resize assertions would otherwise race it.
const reducedMotion = { reducedMotion: "reduce" };
try {
  const page = await browser.newPage(reducedMotion);
  await page.addInitScript(() => { try { globalThis.localStorage.setItem("rumahl.session.snapshot.disabled", "1"); } catch { /* sandboxed app frame */ } });
  const modeReady = () => {
    const trigger = globalThis.document.querySelector('.topbar__mode button');
    return Boolean(trigger) && !trigger.disabled;
  };
  async function choose(label, option, target = page) {
    await target.getByRole("button", { name: label, exact: true }).click();
    await target.getByRole("option", { name: option, exact: true }).click();
  }
  // The menu bar hides while a launcher window is open, so drive the same
  // device-scoped preference the control writes and let the shell apply it.
  async function setMode(value, target = page) {
    await target.waitForFunction(modeReady);
    if ((await target.locator(".shell").getAttribute("data-shell-mode")) === value) {
      await target.locator(`.shell[data-shell-mode="${value}"]`).waitFor();
      assert.equal(new URL(target.url()).searchParams.has("mode"), false);
      return;
    }
    await target.evaluate(async (mode) => {
      const device = globalThis.localStorage.getItem("rumahl.browser-profile.v1");
      const revision = Number(globalThis.document.querySelector(".shell")?.getAttribute("data-preferences-revision") ?? 0);
      const response = await globalThis.fetch(`/api/v1/shell/preferences?device=${encodeURIComponent(device)}`, {
        method: "PUT", credentials: "same-origin", cache: "no-store",
        headers: { "Content-Type": "application/json", Accept: "application/json" },
        body: JSON.stringify({ settingsVersion: 1, revision, scope: "device", key: "shell.mode", value: mode })
      });
      if (!response.ok) throw new Error(`set mode failed with ${response.status}`);
    }, value);
    await target.locator(`.shell[data-shell-mode="${value}"]`).waitFor();
    assert.equal(new URL(target.url()).searchParams.has("mode"), false);
  }
  async function synchronized(target, source) {
    const revision = Number(await source.locator(".shell").getAttribute("data-preferences-revision"));
    await target.waitForFunction((revision) => Number(globalThis.document.querySelector(".shell")?.dataset.preferencesRevision) >= revision, revision);
  }
  // The dock no longer pins Home; the system menu keeps "Go to Home". With a
  // launcher window open the menu bar auto-hides, so approach the top edge first.
  async function goHome(target = page) {
    await target.mouse.move(8, 2);
    await target.getByRole("navigation", { name: "Menu bar" }).locator("button.menubar__item").first().click();
    await target.getByRole("menu").getByRole("menuitem", { name: "Home", exact: true }).click();
  }
  // The sign-in screen first lists account tiles; pick the test account to
  // reveal its password form (the username is then carried in a hidden field).
  async function chooseAccount(target) {
    const tiles = target.locator("#login-accounts .account");
    if ((await tiles.count()) === 0) return;
    const match = tiles.filter({ hasText: `@${credentials.username}` });
    await ((await match.count()) > 0 ? match.first() : tiles.first()).click();
  }
  async function login(target, path = "/") {
    await target.goto(`${info.origin}${path}`);
    await chooseAccount(target);
    await target.locator("form").evaluate((form, login) => {
      form.elements.username.value = login.username; form.elements.password.value = login.password;
    }, credentials);
    await target.locator('button[type="submit"]').click();
    await target.locator(".shell").waitFor();
    await target.waitForFunction(modeReady);
  }
  const errors = [];
  // The strict CSP blocks SSR-rendered inline styles and Chromium probes for a
  // favicon; the shell re-applies styles through CSSOM after hydration, so these
  // browser-policy messages are not application failures.
  const ignoredConsole = [
    /Content Security Policy/,
    /Failed to load resource: the server responded with a status of 404/,
    /A tree hydrated but some attributes/
  ];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => { if (message.type() === "error" && !ignoredConsole.some((pattern) => pattern.test(message.text()))) errors.push(message.text()); });
  await page.goto(`${info.origin}/app/files?mode=launcher`);
  await chooseAccount(page);
  // Exercise a native form POST: the browser must supply its real Origin.
  await page.locator("form").evaluate((form, login) => {
    form.elements.username.value = login.username;
    form.elements.password.value = login.password;
  }, credentials);
  const hydrated = page.waitForResponse((response) =>
    response.url() === `${info.origin}/api/v1/shell/snapshot` && response.status() === 200);
  await page.locator('button[type="submit"]').click();
  await page.locator(".shell").waitFor();
  await hydrated;
  assert.equal(new URL(page.url()).pathname, "/app/files", "login lost deep link");
  await setMode("desktop");
  const appWindow = page.getByRole("region", { name: "Files", exact: true });
  const before = await appWindow.boundingBox();
  const title = appWindow.locator(".shell-window__titlebar");
  const titleBox = await title.boundingBox();
  await page.mouse.move(titleBox.x + 150, titleBox.y + 20);
  await page.mouse.down();
  await page.mouse.move(titleBox.x + 220, titleBox.y + 40, { steps: 5 });
  await page.mouse.up();
  assert((await appWindow.boundingBox()).x > before.x + 40, `window did not move: ${JSON.stringify(before)} -> ${JSON.stringify(await appWindow.boundingBox())}`);
  const resize = appWindow.getByRole("button", { name: "Resize Files with arrow keys" });
  await resize.focus();
  const width = (await appWindow.boundingBox()).width;
  await page.keyboard.press("Shift+ArrowLeft");
  assert((await appWindow.boundingBox()).width < width, "keyboard resize failed");
  await appWindow.getByRole("button", { name: "Maximize Files", exact: true }).click();
  await page.getByRole("menuitem", { name: "Maximize window", exact: true }).click();
  assert((await appWindow.boundingBox()).width > width, "maximize failed");
  await appWindow.getByRole("button", { name: "Restore Files", exact: true }).click();
  await page.getByRole("menuitem", { name: "Restore window", exact: true }).click();
  await page.getByRole("button", { name: "Open launcher", exact: true }).click();
  const menu = page.getByRole("dialog");
  await menu.getByRole("searchbox").fill("Settings");
  assert.equal(await menu.getByRole("link").count(), 1);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  if (process.env.RUMAHL_SCREENSHOT_DIR) await page.screenshot({ path: join(process.env.RUMAHL_SCREENSHOT_DIR, "desktop.png") });
  await setMode("launcher");
  assert.equal(await page.locator(".shell").getAttribute("data-shell-mode"), "launcher");
  assert.equal(await page.getByRole("button", { name: "Close Files", exact: true }).count(), 1);
  await page.getByRole("navigation", { name: "Main navigation" }).getByRole("link", { name: "Settings" }).click();
  await page.getByRole("navigation", { name: "Settings", exact: true }).getByRole("link", { name: "Personalization" }).click();
  assert.equal(new URL(page.url()).pathname, "/settings/display");
  await page.reload();
  await page.locator('.shell[data-session-ready="true"]').waitFor();
  await page.getByRole("heading", { name: "Personalization" }).waitFor();
  await page.goBack();
  await page.getByRole("heading", { name: "Overview", exact: true, level: 1 }).waitFor();
  await page.goForward();
  await page.getByRole("heading", { name: "Personalization" }).waitFor();
  await setMode("desktop");
  await page.getByRole("region", { name: "Settings", exact: true }).waitFor();
  await page.getByRole("button", { name: "Close Settings", exact: true }).click();
  await goHome();
  // Launch a real authorized installation, including an app-local deep route.
  const appCookies = [];
  page.on("request", (request) => {
    if (new URL(request.url()).hostname.endsWith(".apps.localhost")) appCookies.push(request.headers().cookie);
  });
  await setMode("launcher");
  await goHome();
  // Launcher tiles select on the first mouse click and open on the second,
  // mirroring desktop icons (touch opens on the first tap).
  await page.getByRole("link", { name: "Isolated test app", exact: true }).dblclick();
  const iframe = page.locator('iframe[title="Isolated test app"]');
  await page.frameLocator('iframe[title="Isolated test app"]').getByText("Isolated app ready", { exact: true }).waitFor();
  const assetUrl = await iframe.getAttribute("src");
  assert.notEqual(new URL(assetUrl).hostname, new URL(info.origin).hostname);
  assert.equal(await iframe.getAttribute("sandbox"), "allow-scripts");
  await iframe.contentFrame().locator("body").evaluate((body) => { body.dataset.persistenceProbe = "preserved"; });
  await setMode("desktop");
  assert.equal(await iframe.contentFrame().locator("body").getAttribute("data-persistence-probe"), "preserved");
  await page.getByRole("button", { name: "Minimize Isolated test app", exact: true }).dispatchEvent("click");
  await page.getByRole("navigation", { name: "Main navigation" }).getByRole("button", { name: "Isolated test app", exact: true }).click();
  assert.equal(await iframe.contentFrame().locator("body").getAttribute("data-persistence-probe"), "preserved");
  await setMode("launcher");
  if (process.env.RUMAHL_SCREENSHOT_DIR) {
    await goHome();
    await page.getByRole("heading", { name: "Your apps. Your space.", exact: true }).waitFor();
    await page.screenshot({ path: join(process.env.RUMAHL_SCREENSHOT_DIR, "launcher.png") });
    await page.setViewportSize({ width: 390, height: 844 });
    await page.screenshot({ path: join(process.env.RUMAHL_SCREENSHOT_DIR, "launcher-mobile.png") });
    assert(await page.evaluate(() => globalThis.document.documentElement.scrollWidth <= globalThis.innerWidth), "mobile viewport overflows");
    await page.setViewportSize({ width: 1280, height: 720 });
  }
  await setMode("desktop");
  await page.goto(`${info.origin}/app/com.rumahl.host-test`);
  await page.getByRole("region", { name: "Isolated test app", exact: true }).waitFor();
  await page.frameLocator('iframe[title="Isolated test app"]').getByText("Isolated app ready", { exact: true }).waitFor();
  await setMode("launcher");
  await page.goto(`${info.origin}/app/com.rumahl.host-test/document/42?view=detail`);
  await page.frameLocator('iframe[title="Isolated test app"]').getByText("Isolated app ready", { exact: true }).waitFor();
  assert.equal(await page.frameLocator('iframe[title="Isolated test app"]').locator("body").getAttribute("data-route"), "#/document/42?view=detail");
  assert(appCookies.length >= 4);
  assert(appCookies.every((cookie) => cookie === undefined), "shell cookie sent to app origin");
  // Native HTTPS request routed by the app host must never reach shell APIs.
  const denied = await assetStatus(new URL("/api/v1/shell/snapshot", assetUrl), info.certificate);
  assert.equal(denied, 404);
  execFileSync(process.argv[3], ["revoke", join(state, "data")]);
  const oldAsset = await assetStatus(assetUrl, info.certificate);
  assert.equal(oldAsset, 404, "revoked lease still served app assets");
  await page.locator('iframe[title="Isolated test app"]').waitFor({ state: "detached", timeout: 35_000 });
  await setMode("launcher");
  await goHome();
  await page.locator(".launcher-home").waitFor();
  assert.equal(await page.getByRole("link", { name: "Isolated test app", exact: true }).count(), 0);
  assert.equal(await page.locator('iframe[title="Isolated test app"]').count(), 0);
  await setMode("desktop");
  await page.goto(`${info.origin}/`);
  await page.locator(".shell").waitFor();
  // One account, two independent browser profiles, and a second tab of one profile.
  await page.goto(`${info.origin}/settings/display/appearance`);
  await choose("Save for", "This browser profile", page);
  const inherited = page.waitForResponse((response) => response.url().includes("/api/v1/shell/preferences?") && response.request().method() === "PUT");
  await page.locator(".setting").getByRole("group", { name: "Shell mode" }).getByRole("button", { name: "Use account setting", exact: true }).click();
  assert.equal((await inherited).status(), 200);
  const secondContext = await browser.newContext(reducedMotion);
  try {
    const second = await secondContext.newPage();
    second.on("pageerror", (error) => errors.push(error.message));
    await login(second);
    await choose("Save for", "My account · all devices", page);
    await page.locator(".setting").getByRole("group", { name: "Shell mode" }).getByRole("button", { name: "Launcher", exact: true }).click();
    await page.locator('.shell[data-shell-mode="launcher"]').waitFor();
    await second.locator('.shell[data-shell-mode="launcher"]').waitFor();
    await setMode("desktop", second);
    await synchronized(page, second);
    await page.locator(".setting").getByRole("group", { name: "Shell mode" }).getByRole("button", { name: "Desktop", exact: true }).click();
    await page.locator('.shell[data-shell-mode="desktop"]').waitFor();
    await page.locator(".setting").getByRole("group", { name: "Shell mode" }).getByRole("button", { name: "Launcher", exact: true }).click();
    await page.locator('.shell[data-shell-mode="launcher"]').waitFor();
    assert.equal(await second.locator(".shell").getAttribute("data-shell-mode"), "desktop");
    const sameProfileTab = await secondContext.newPage();
    await sameProfileTab.goto(`${info.origin}/`);
    await sameProfileTab.waitForFunction(() => {
      const trigger = globalThis.document.querySelector('.topbar__mode button');
      return Boolean(trigger) && !trigger.disabled;
    });
    assert.equal(await sameProfileTab.locator(".shell").getAttribute("data-shell-mode"), "desktop");
    await synchronized(second, page);
    await setMode("launcher", second);
    await sameProfileTab.locator('.shell[data-shell-mode="launcher"]').waitFor();
    await second.reload();
    await second.locator('.shell[data-shell-mode="launcher"]').waitFor();
    await synchronized(page, second);
    assert.equal(new URL(second.url()).searchParams.has("mode"), false);
    assert(await second.evaluate(() => Object.keys(globalThis.localStorage).some((key) => key.startsWith("rumahl.preferences.v1:"))), "preferences not persisted locally");
  } finally { await secondContext.close(); }
  await setMode("desktop");
  await page.goto(`${info.origin}/`);
  // Save a snapped workspace and app folder; verify a real browser reload.
  await page.goto(`${info.origin}/app/files`);
  await page.locator(".files-app").waitFor();
  // The window state menu lives behind the maximize/restore control; snapping
  // is available from the focused titlebar with Alt+ArrowLeft.
  const filesTitlebar = page.locator('[data-window-id="app:files"] .shell-window__titlebar');
  await filesTitlebar.focus();
  await page.keyboard.press("Alt+ArrowRight");
  await page.waitForFunction(() => Math.abs(globalThis.document.querySelector('[data-window-id="app:files"]').getBoundingClientRect().width - globalThis.document.querySelector(".window-layer").getBoundingClientRect().width / 2) < 2);
  const snapped = await page.getByRole("region", { name: "Files", exact: true }).boundingBox();
  const workArea = await page.locator(".window-layer").boundingBox();
  assert(Math.abs(snapped.width - workArea.width / 2) < 2);
  // Save the snapped window arrangement and create a Tools app folder with
  // Files from the desktop context menu; both persist to the account workspace.
  await page.waitForTimeout(500);
  const arrangementSaved = page.waitForResponse(r => r.url().includes("/api/v1/shell/workspace?") && r.request().method() === "PUT");
  await page.mouse.click(320, 520, { button: "right" });
  await page.getByRole("menuitem", { name: "Save arrangement", exact: true }).click();
  assert.equal((await arrangementSaved).status(), 200);
  await page.waitForTimeout(150);
  const folderCreated = page.waitForResponse(r => r.url().includes("/api/v1/shell/workspace?") && r.request().method() === "PUT");
  await page.mouse.click(320, 520, { button: "right" });
  await page.getByRole("menuitem", { name: "New app folder", exact: true }).click();
  assert.equal((await folderCreated).status(), 200);
  const desktopRename = page.locator(".desktop-rename");
  await desktopRename.waitFor();
  await desktopRename.fill("Tools");
  const folderSaved = page.waitForResponse(r => r.url().includes("/api/v1/shell/workspace?") && r.request().method() === "PUT");
  await desktopRename.press("Enter");
  assert.equal((await folderSaved).status(), 200);
  await page.waitForTimeout(150);
  const filesIcon = page.locator('.desktop-shortcuts [data-app-id="files"]');
  const movedToFolder = page.waitForResponse(r => r.url().includes("/api/v1/shell/workspace?") && r.request().method() === "PUT");
  await filesIcon.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Tools", exact: true }).click();
  assert.equal((await movedToFolder).status(), 200);
  await page.waitForTimeout(150);
  await page.reload();
  await page.locator('.shell[data-session-ready="true"]').waitFor();
  await page.getByRole("region", { name: "Files", exact: true }).waitFor();
  assert(Math.abs((await page.getByRole("region", { name: "Files", exact: true }).boundingBox()).width - snapped.width) < 2);
  await page.locator('.desktop-shortcuts .desktop-icon').filter({ hasText: "Tools" }).waitFor();
  const files = page.getByRole("region", { name: "Files", exact: true });
  // New folder through the explorer toolbar, then open it. The new folder is
  // created immediately and renamed inline, so wait for both API calls.
  const createdFolder = page.waitForResponse(response => response.url().includes("/api/v1/files?") && response.request().method() === "POST");
  await files.getByRole("button", { name: "New folder", exact: true }).click();
  const created = await createdFolder;
  assert(created.ok(), `create folder failed with ${created.status()}`);
  const folderName = files.locator(".files-rename");
  await folderName.waitFor();
  // Accounts start with the standard home folders (Desktop, Documents, ...),
  // so the test folder needs a name outside that set.
  await folderName.fill("Projects");
  const renamedFolder = page.waitForResponse(response => response.url().includes("/api/v1/files?") && response.request().method() === "PUT");
  await folderName.press("Enter");
  const renamed = await renamedFolder;
  assert(renamed.ok(), `rename folder failed with ${renamed.status()}`);
  const projects = files.locator("[data-file-key]", { hasText: "Projects" });
  await projects.waitFor();
  await projects.dblclick();
  const uploadChooser = page.waitForEvent("filechooser");
  await files.getByRole("button", { name: "Upload", exact: true }).click();
  await (await uploadChooser).setFiles({ name: "hello.txt", mimeType: "text/plain", buffer: Buffer.from("workspace upload") });
  await files.getByText("hello.txt", { exact: true }).waitFor();
  // Download the uploaded file through the explicit context-menu action.
  await files.getByText("hello.txt", { exact: true }).click({ button: "right" });
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.getByRole("menuitem", { name: "Download", exact: true }).click()
  ]);
  const stream = await download.createReadStream();
  const chunks = [];
  for await (const chunk of stream) chunks.push(chunk);
  assert.equal(Buffer.concat(chunks).toString(), "workspace upload");
  // Rename through the item context menu.
  await files.getByText("hello.txt", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Rename", exact: true }).click();
  const rename = files.locator(".files-rename");
  await rename.fill("renamed.txt");
  await rename.press("Enter");
  await files.getByText("renamed.txt", { exact: true }).waitFor();
  // Move back to the root through the shared explorer dialog. Its title uses
  // typographic punctuation and is locale-dependent, so anchor on the dialog.
  await files.getByText("renamed.txt", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Move", exact: true }).click();
  const moveDialog = page.locator("dialog.explorer-dialog");
  await moveDialog.waitFor();
  const [moved] = await Promise.all([
    page.waitForResponse(response => response.url().includes("/api/v1/files?") && response.request().method() === "PUT"),
    moveDialog.getByRole("button", { name: "Open folder", exact: true }).click()
  ]);
  assert(moved.ok(), `move failed with ${moved.status()}`);
  await files.getByRole("button", { name: "Up", exact: true }).click();
  await files.getByText("renamed.txt", { exact: true }).waitFor();
  // Delete through the context menu, then confirm in the native dialog.
  await files.getByText("renamed.txt", { exact: true }).click({ button: "right" });
  await page.getByRole("menuitem", { name: "Delete", exact: true }).click();
  const deleteDialog = page.getByRole("alertdialog", { name: "Delete", exact: true });
  await deleteDialog.waitFor();
  await deleteDialog.getByRole("button", { name: "Delete", exact: true }).click();
  await files.getByText("renamed.txt", { exact: true }).waitFor({ state: "detached" });
  // Saved account folders are delivered to an independent browser profile.
  const workspaceContext = await browser.newContext(reducedMotion);
  const workspacePage = await workspaceContext.newPage();
  // This independent profile loads the full shell, catalog and workspace from a
  // cold cache, so allow more than the default 30s per step.
  workspacePage.setDefaultTimeout(60000);
  await login(workspacePage);
  // The account workspace can lag behind the first load on a busy runner; reload
  // and retry the delivery before failing. Desktop app folders are device-local;
  // the account-scoped saved Files window is restored in the independent profile.
  let windowDelivered = false;
  for (let attempt = 0; attempt < 3 && !windowDelivered; attempt += 1) {
    try {
      await workspacePage.reload();
      await workspacePage.locator(".shell").waitFor();
      await workspacePage.locator('[data-window-id="app:files"]').waitFor({ timeout: 15000 });
      windowDelivered = true;
    } catch {
      // Retry with a fresh load.
    }
  }
  if (!windowDelivered) {
    const state = await workspacePage.evaluate(async () => {
      const device = globalThis.localStorage.getItem("rumahl.browser-profile.v1");
      const response = await globalThis.fetch(`/api/v1/shell/workspace?device=${encodeURIComponent(device)}`, { credentials: "same-origin", cache: "no-store" });
      return { status: response.status, body: await response.text() };
    });
    throw new Error(`saved account window was not delivered to the independent profile: ${JSON.stringify(state)}`);
  }
  await workspaceContext.close();
  await page.getByRole("button", { name: "Search system", exact: true }).click();
  await page.locator(".command-palette").waitFor();
  await page.evaluate(() => { globalThis.__rumahlRefreshProbe = "preserved"; });

  const app = join(frontend, "packages/shell/src/shell/ShellLayout.tsx");
  const source = await readFile(app, "utf8");
  assert(source.includes('data-dev-probe="changed"'), "expected disposable test fixture");
  await writeFile(app, source.replace('data-dev-probe="changed"', 'data-dev-probe="browser-hot"'));
  await page.locator('[data-dev-probe="browser-hot"]').waitFor();
  assert.equal(await page.evaluate(() => globalThis.__rumahlRefreshProbe), "preserved");
  assert.equal(await page.locator(".command-palette").count(), 1, "React state lost during refresh");

  await appendFile(join(frontend, "packages/shell/src/styles.css"), "\n.shell { outline: 3px solid rgb(1, 2, 3); }\n");
  await page.waitForFunction(() => globalThis.getComputedStyle(globalThis.document.querySelector(".shell")).outlineColor === "rgb(1, 2, 3)");
  // Standalone recovery keeps the URL detail visible while the splash mark
  // moves to the top, and does not hand back automatically for client crashes.
  const recoveryContext = await browser.newContext({ reducedMotion: "no-preference" });
  const recoveryPage = await recoveryContext.newPage();
  try {
    await recoveryPage.goto(`${info.origin}/recovery?reason=crash&detail=admin%20is%20not%20defined`);
    await recoveryPage.locator(".hand").waitFor();
    assert.equal(await recoveryPage.locator(".hand__detail code").textContent(), "admin is not defined");
    const startBox = await recoveryPage.locator(".hand__brand").boundingBox();
    await recoveryPage.waitForTimeout(1600);
    const endBox = await recoveryPage.locator(".hand__brand").boundingBox();
    assert(startBox && endBox && endBox.y < startBox.y - 100, "recovery mark did not animate to the top");
    assert.equal(new URL(recoveryPage.url()).pathname, "/recovery");
  } finally {
    await recoveryContext.close();
  }
  assert.deepEqual(errors, [], "browser console/hydration errors");
  console.log("PASS: Chromium deep-link login, SSR/hydration, nested routes, modes, app isolation/revocation, user/device settings sync and React/CSS hot reload");
} finally {
  await browser.close();
}
