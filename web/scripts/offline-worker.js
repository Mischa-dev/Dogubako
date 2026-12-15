/* Build-time template for the opt-in standalone distribution. */
const { manifest, assets } = __DOGUBAKO_DISTRIBUTION__;
const scope = self.registration.scope;
const prefix = 'dogubako-offline:' + encodeURIComponent(scope) + ':';
const cacheName = prefix + manifest.revision;
const urls = new Set(assets.map(a => new URL(a.path, scope).href));
const manifestUrl = new URL('offline.json', scope).href;
const indexUrl = new URL('index.html', scope).href;
const pinsUrl = new URL('.offline-clients', scope).href;
const assetPrefix = new URL('assets/', scope).href;

// A routine browser update check for an installed worker must never download a new edition.
if (new URL(self.location.href).searchParams.get('v') !== manifest.revision) {
  throw new Error('The static build changed. Refresh offline access in Settings.');
}

function isBrowserPage(href) {
  if (!href) return false;
  const url = new URL(href);
  const path = url.origin + url.pathname;
  return (path === scope || path === indexUrl) && (!url.search || url.search === '?mode=browser');
}

async function notify(extra) {
  for (const client of await self.clients.matchAll({ type: 'window', includeUncontrolled: true })) {
    if (isBrowserPage(client.url)) client.postMessage({ type: 'dogubako-offline', revision: manifest.revision, ...extra });
  }
}

self.addEventListener('install', event => {
  event.waitUntil((async () => {
    // Keep a complete, previously verified copy intact if registration is retried.
    if (await caches.match(manifestUrl, { cacheName })) { await self.skipWaiting(); return; }
    const cache = await caches.open(cacheName);
    let completed = 0;
    try {
      for (const asset of assets) {
        const url = new URL(asset.path, scope);
        const response = await fetch(url, { credentials: 'omit', redirect: 'error', cache: 'reload' });
        if (!response.ok || response.type === 'opaque') throw Error('Could not download ' + asset.path);
        const bytes = await response.clone().arrayBuffer();
        const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
        const hex = Array.from(hash, b => b.toString(16).padStart(2, '0')).join('');
        if (bytes.byteLength !== asset.bytes || hex !== asset.hash) throw Error('Build changed during download: ' + asset.path);
        await cache.put(url, response);
        completed += asset.bytes;
        await notify({ completed });
      }
      await cache.put(manifestUrl, new Response(JSON.stringify(manifest), { headers: { 'Content-Type': 'application/json' } }));
      await self.skipWaiting();
    } catch (err) {
      await caches.delete(cacheName);
      await notify({ error: err instanceof Error ? err.message : String(err) });
      throw err;
    }
  })());
});

// Retired copies pin opaque client IDs once, when the next worker takes over.
// The IDs live alongside the verified files so cleanup survives worker restarts.
async function retiredNames() {
  return (await caches.keys()).filter(key => key.startsWith(prefix) && key !== cacheName);
}

async function retainOpenClients() {
  const clients = await self.clients.matchAll({ includeUncontrolled: true, type: 'all' });
  const previousClients = new Set();
  const newlyRetired = [];
  for (const name of await retiredNames()) {
    const pins = await caches.match(pinsUrl, { cacheName: name });
    if (pins) {
      for (const id of await pins.json()) previousClients.add(id);
    } else if (await caches.match(manifestUrl, { cacheName: name })) {
      newlyRetired.push(name); // A partial install has no completion marker.
    }
  }
  for (const name of newlyRetired) {
    const ids = [];
    for (const client of clients) {
      // A tab from A need not pin edition B when the user upgrades again to C.
      if (previousClients.has(client.id)) continue;
      if (isBrowserPage(client.url) || (client.type === 'worker' && await caches.match(client.url, { cacheName: name }))) {
        ids.push(client.id);
      }
    }
    const cache = await caches.open(name);
    await cache.put(pinsUrl, new Response(JSON.stringify(ids)));
  }
}

async function collectRetired() {
  const names = await retiredNames();
  if (!names.length) return;
  const live = new Set((await self.clients.matchAll({ includeUncontrolled: true, type: 'all' })).map(c => c.id));
  for (const name of names) {
    const pins = await caches.match(pinsUrl, { cacheName: name });
    if (pins && !(await pins.json()).some(id => live.has(id))) await caches.delete(name);
  }
}

function isBuildAsset(href) {
  return href.startsWith(assetPrefix) && !new URL(href).search;
}

async function retiredAsset(url) {
  if (!isBuildAsset(url)) return;
  for (const name of await retiredNames()) {
    // Consult only a verified, retired build. A new install may have a partial cache.
    if (!await caches.match(pinsUrl, { cacheName: name })) continue;
    const response = await caches.match(url, { cacheName: name });
    if (response) return response;
  }
}

self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    await retainOpenClients();
    await self.clients.claim();
    await collectRetired();
    await notify({ installed: true });
  })());
});

async function fromCache(url, request) {
  return (await caches.match(url, { cacheName })) ?? fetch(request);
}

async function networkOrSaved(request, url) {
  try {
    const live = await fetch(request);
    return live.ok ? live : (await caches.match(url, { cacheName })) ?? live;
  } catch (err) {
    const saved = await caches.match(url, { cacheName });
    if (saved) return saved;
    throw err;
  }
}

self.addEventListener('fetch', event => {
  const request = event.request;
  if (request.method !== 'GET' || request.headers.has('range') || request.headers.has('authorization')) return;
  if (request.mode === 'navigate') {
    if (!isBrowserPage(request.url)) return;
    // The HTML and its lazy-loaded tools must come from the same verified edition.
    event.waitUntil(collectRetired());
    event.respondWith(fromCache(indexUrl, request));
    return;
  }
  // API routes, uploaded files, query strings and other origins never enter this path.
  if (!urls.has(request.url) && request.url !== manifestUrl && !isBuildAsset(request.url)) return;
  if (request.referrer && new URL(request.referrer).searchParams.get('mode') === 'server') return;
  if (request.destination === 'worker' || request.url === manifestUrl) event.waitUntil(collectRetired());
  event.respondWith((async () => {
    const client = event.clientId && await self.clients.get(event.clientId);
    if (!client) return fetch(request);
    if (!isBrowserPage(client.url)) {
      if (client.type !== 'worker' || !(urls.has(client.url) || await retiredAsset(client.url))) return fetch(request);
    }
    if (request.url === manifestUrl) return networkOrSaved(request, manifestUrl);
    if (urls.has(request.url)) return fromCache(request.url, request);
    return (await retiredAsset(request.url)) ?? fetch(request);
  })());
});
