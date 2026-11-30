/* Build-time template for the opt-in standalone distribution. */
const { manifest, assets } = __DOGUBAKO_DISTRIBUTION__;
const scope = self.registration.scope;
const prefix = 'dogubako-offline:' + encodeURIComponent(scope) + ':';
const cacheName = prefix + manifest.revision;
const urls = new Set(assets.map(a => new URL(a.path, scope).href));
const manifestUrl = new URL('offline.json', scope).href;
const indexUrl = new URL('index.html', scope).href;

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

self.addEventListener('activate', event => {
  event.waitUntil((async () => {
    await self.clients.claim();
    await notify({ installed: true });
    for (const key of await caches.keys()) {
      if (key.startsWith(prefix) && key !== cacheName) await caches.delete(key);
    }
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
    event.respondWith(fromCache(indexUrl, request));
    return;
  }
  // API routes, uploaded files, query strings and other origins never enter this path.
  if (!urls.has(request.url) && request.url !== manifestUrl) return;
  if (request.referrer && new URL(request.referrer).searchParams.get('mode') === 'server') return;
  event.respondWith((async () => {
    const client = event.clientId && await self.clients.get(event.clientId);
    if (!client || !(isBrowserPage(client.url) || (client.type === 'worker' && urls.has(client.url)))) return fetch(request);
    if (request.url === manifestUrl) return networkOrSaved(request, manifestUrl);
    return fromCache(request.url, request);
  })());
});
