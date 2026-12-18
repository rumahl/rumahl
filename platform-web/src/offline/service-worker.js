/* Only this public, account-independent offline kit is ever persisted. */
const VERSION = '1.6.0';
const CACHE = 'rumahl-os-offline-v7';
// The offline page is fully self-contained, so it renders even when nothing
// else can be fetched. Only this public, account-independent kit is persisted.
const RESOURCES = ['/offline', '/splash'];

function timeoutSignal(ms) {
  try {
    if (typeof AbortSignal !== 'undefined' && typeof AbortSignal.timeout === 'function') {
      return AbortSignal.timeout(ms);
    }
  } catch { /* fall through to a controller */ }
  const controller = new AbortController();
  setTimeout(() => controller.abort(), ms);
  return controller.signal;
}
// Neutral, well-known connectivity endpoints. They answer with an empty 204 and
// are the only external requests the offline kit ever makes. Replace or remove
// them to match a deployment's policy.
const CONNECTIVITY_PROBES = [
  'https://connectivitycheck.gstatic.com/generate_204',
  'https://cp.cloudflare.com/generate_204',
];

/**
 * Distinguishes "this device has no network" from "rumahl OS is unreachable but
 * this device is online". The page cannot make these probes (its CSP is
 * `connect-src 'self'`); the worker can.
 */
async function classifyConnectivity() {
  if (typeof self.navigator?.onLine === 'boolean' && self.navigator.onLine === false) return 'device';
  for (const url of CONNECTIVITY_PROBES) {
    try {
      await fetch(new Request(url, { mode: 'no-cors', cache: 'no-store', signal: timeoutSignal(4000) }));
      return 'server';
    } catch { /* try the next probe */ }
  }
  return 'device';
}

self.addEventListener('install', event => {
  event.waitUntil((async () => {
    const responses = await Promise.all(RESOURCES.map(async path => {
      const response = await fetch(path, { credentials: 'omit', cache: 'reload', redirect: 'error' });
      const policy = response.headers.get('cache-control') || '';
      if (!response.ok || !/\bpublic\b/i.test(policy) || /private|no-store/i.test(policy)) throw new Error('Offline resource must be public');
      return [path, response];
    }));
    const cache = await caches.open(CACHE);
    await Promise.all(responses.map(([path, response]) => cache.put(path, response)));
    // A broken or outdated offline worker must be replaced as soon as a new
    // image ships; otherwise a phone with the app permanently open (iOS PWA)
    // can stay stuck on the old navigation fallback forever.
    await self.skipWaiting?.();
  })());
});
self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    for (const key of await caches.keys()) {
      if (key.startsWith('rumahl-os-offline-') && key !== CACHE) await caches.delete(key);
    }
    await self.clients.claim();
  })());
});
self.addEventListener('fetch', event => {
  const request = event.request;
  const url = new URL(request.url);
  // No POST interception, offline writes, credentials cache, or app iframe fallback.
  if (request.method !== 'GET' || url.origin !== self.location.origin) return;
  if (!url.search && RESOURCES.includes(url.pathname)) {
    event.respondWith((async () => (await (await caches.open(CACHE)).match(url.pathname)) || fetch(request))());
    return;
  }
  if (request.mode !== 'navigate' || request.destination !== 'document') return;
  // Recovery and shell navigations fall back to the offline kit too, so a dead
  // device never shows the browser's own error page.
  if (/^\/(api|oauth2|logout)(\/|$)/.test(url.pathname)) return;
  // Online navigations always go straight to the network. A short splash
  // timeout used to replace slow responses with a second navigation; on iOS
  // Safari that redirect/perception mismatch could pin the offline screen.
  // Instead only a real network failure falls back to the generic offline kit.
  //
  // WebKit can return an opaque redirect (or reject) for fetch(navigation
  // request) because navigation requests use redirect: "manual". Fetch an
  // explicit same-origin GET that follows redirects when needed.
  const followRedirects = () => new Request(request.url, {
    method: 'GET',
    headers: { Accept: 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8' },
    credentials: 'include',
    cache: 'no-store',
    redirect: 'follow',
  });
  event.respondWith((async () => {
    try {
      const response = await fetch(request);
      if (response && (response.type === 'opaqueredirect' || response.status === 0)) {
        return await fetch(followRedirects());
      }
      return response;
    } catch {
      try {
        return await fetch(followRedirects());
      } catch { /* device or server unreachable */ }
      const offline = await (await caches.open(CACHE)).match('/offline');
      if (!offline) return Response.error();
      const headers = new Headers(offline.headers);
      headers.set('cache-control', 'no-store');
      return new Response(await offline.blob(), { status: 503, statusText: 'Offline', headers });
    }
  })());
});

async function updateAppBadge(count) {
  const value = Math.max(0, Math.min(9999, Math.floor(Number(count) || 0)));
  const navigatorBadge = self.navigator;
  const registrationBadge = self.registration;
  try {
    if (value > 0) {
      if (typeof navigatorBadge?.setAppBadge === 'function') await navigatorBadge.setAppBadge(value);
      else if (typeof registrationBadge?.setAppBadge === 'function') await registrationBadge.setAppBadge(value);
    } else {
      if (typeof navigatorBadge?.clearAppBadge === 'function') await navigatorBadge.clearAppBadge();
      else if (typeof registrationBadge?.clearAppBadge === 'function') await registrationBadge.clearAppBadge();
    }
  } catch { /* Badging is optional and may be denied by the browser. */ }
}

// Push notifications and clicks focus an existing app window when possible.
self.addEventListener('push', event => {
  let payload = {};
  try { payload = event.data ? event.data.json() : {}; } catch { payload = { body: event.data?.text?.() || '' }; }
  const title = typeof payload.title === 'string' && payload.title.trim() ? payload.title.slice(0, 128) : 'rumahl OS';
  const options = {
    body: typeof payload.body === 'string' ? payload.body.slice(0, 512) : '',
    icon: '/icon-512.png',
    badge: '/icon-512.png',
    tag: typeof payload.tag === 'string' ? payload.tag.slice(0, 64) : undefined,
    data: { url: typeof payload.url === 'string' && payload.url.startsWith('/') ? payload.url : '/' }
  };
  event.waitUntil(Promise.all([
    self.registration?.showNotification?.(title, options),
    payload.badge === undefined ? Promise.resolve() : updateAppBadge(payload.badge)
  ]));
});

self.addEventListener('notificationclick', event => {
  event.notification.close();
  const url = event.notification.data?.url || '/';
  event.waitUntil((async () => {
    if (!self.clients?.matchAll) return;
    const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
    const existing = windows.find(client => new URL(client.url).origin === self.location.origin);
    if (existing) {
      if (typeof existing.focus === 'function') await existing.focus();
      if (typeof existing.navigate === 'function') await existing.navigate(url).catch(() => undefined);
      return;
    }
    await self.clients.openWindow?.(url);
  })());
});

// Read-only diagnostics: never include account or session data.
self.addEventListener('message', event => {
  const data = event.data || {};
  // The page asks a waiting worker to take over after the user confirms the
  // update. Nothing activates without that explicit reload request.
  if (data.type === 'RUMAHL_SKIP_WAITING') {
    event.waitUntil(self.skipWaiting());
    return;
  }
  if (data.type === 'RUMAHL_SET_BADGE') {
    event.waitUntil(updateAppBadge(data.count));
    return;
  }
  if (data.type === 'RUMAHL_CLEAR_BADGE') {
    event.waitUntil(updateAppBadge(0));
    return;
  }
  if (data.type === 'RUMAHL_CONNECTIVITY' && event.ports?.[0]) {
    event.waitUntil((async () => {
      const connectivity = await classifyConnectivity();
      event.ports[0].postMessage({ connectivity });
    })());
    return;
  }
  if (data.type !== 'RUMAHL_STATUS' || !event.ports?.[0]) return;
  event.waitUntil((async () => {
    const cache = await caches.open(CACHE);
    const resources = await Promise.all(RESOURCES.map(path => cache.match(path)));
    event.ports[0].postMessage({ version: VERSION, cached: resources.filter(Boolean).length, total: RESOURCES.length });
  })());
});
