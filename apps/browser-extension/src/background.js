// Dogubako browser extension: background script (a service worker in Chrome and Edge,
// an event page in Firefox). It adds right-click actions, reads the file that was
// clicked, and hands it to the Dogubako page that ships inside the extension.
// Files never leave the computer: the only request is to the site the file is already on.

const ext = globalThis.browser ?? globalThis.chrome;

const APP_PAGE = 'app/index.html';
const DB = 'dogubako-extension';
const STORE = 'handoff';
const MESSAGE = 'dogubako:handoff';
/** The browser edition accepts up to 128 MiB per run. */
const MAX_BYTES = 128 * 1024 * 1024;
/** Handoffs nobody took (a tab closed while loading) are removed after this long. */
const STALE_MS = 10 * 60 * 1000;

const PDF_LINKS = ['*://*/*.pdf', '*://*/*.PDF', '*://*/*.pdf?*', '*://*/*.PDF?*'];

/** Menu entries. `tool` opens that tool with the file; without it the drop screen asks what to do. */
const MENU = [
  { id: 'image', title: 'Dogubako', contexts: ['image'] },
  { id: 'image-open', parentId: 'image', title: 'Open in Dogubako…', contexts: ['image'] },
  { id: 'image-sep', parentId: 'image', type: 'separator', contexts: ['image'] },
  { id: 'image-png', parentId: 'image', title: 'Convert to PNG', contexts: ['image'], tool: 'image.convert', params: { format: 'png' } },
  { id: 'image-jpg', parentId: 'image', title: 'Convert to JPEG', contexts: ['image'], tool: 'image.convert', params: { format: 'jpg' } },
  { id: 'image-webp', parentId: 'image', title: 'Convert to WebP', contexts: ['image'], tool: 'image.convert', params: { format: 'webp' } },
  { id: 'image-compress', parentId: 'image', title: 'Compress', contexts: ['image'], tool: 'image.compress' },
  { id: 'image-strip', parentId: 'image', title: 'Remove metadata', contexts: ['image'], tool: 'image.strip_metadata' },
  { id: 'image-ocr', parentId: 'image', title: 'Copy text from image (OCR)', contexts: ['image'], tool: 'image.ocr' },

  { id: 'pdf', title: 'Dogubako', contexts: ['link'], targetUrlPatterns: PDF_LINKS },
  { id: 'pdf-open', parentId: 'pdf', title: 'Open PDF in Dogubako…', contexts: ['link'], targetUrlPatterns: PDF_LINKS },
  { id: 'pdf-compress', parentId: 'pdf', title: 'Compress PDF', contexts: ['link'], targetUrlPatterns: PDF_LINKS, tool: 'pdf.compress' },
  { id: 'pdf-images', parentId: 'pdf', title: 'Turn PDF pages into images', contexts: ['link'], targetUrlPatterns: PDF_LINKS, tool: 'pdf.to_images' },

  { id: 'link-open', title: 'Open linked file in Dogubako…', contexts: ['link'] },
  { id: 'text-open', title: 'Open selected text in Dogubako…', contexts: ['selection'] },
];
const BY_ID = new Map(MENU.map((m) => [m.id, m]));

function createMenus() {
  ext.contextMenus.removeAll(() => {
    for (const { tool: _t, params: _p, ...item } of MENU) ext.contextMenus.create(item, () => void ext.runtime.lastError);
  });
}
ext.runtime.onInstalled.addListener(createMenus);
ext.runtime.onStartup?.addListener(() => void sweep());

// ---- IndexedDB handoff store (the app page reads the same database) ----

function openDb() {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => { if (!req.result.objectStoreNames.contains(STORE)) req.result.createObjectStore(STORE); };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

async function put(id, value) {
  const db = await openDb();
  try {
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE, 'readwrite');
      tx.objectStore(STORE).put({ ...value, at: Date.now() }, id);
      tx.oncomplete = resolve;
      tx.onerror = () => reject(tx.error);
    });
  } finally { db.close(); }
}

/** Remove handoffs that were never picked up. */
async function sweep() {
  const db = await openDb();
  try {
    await new Promise((resolve) => {
      const tx = db.transaction(STORE, 'readwrite');
      const cur = tx.objectStore(STORE).openCursor();
      cur.onsuccess = () => {
        const c = cur.result;
        if (!c) return;
        if (!(Date.now() - (c.value?.at ?? 0) < STALE_MS)) c.delete();
        c.continue();
      };
      tx.oncomplete = resolve;
      tx.onerror = resolve;
    });
  } finally { db.close(); }
}

// ---- Reading the clicked file ----

const EXT_BY_TYPE = {
  'image/png': 'png', 'image/jpeg': 'jpg', 'image/webp': 'webp', 'image/gif': 'gif', 'image/avif': 'avif',
  'image/svg+xml': 'svg', 'image/bmp': 'bmp', 'image/x-icon': 'ico', 'image/vnd.microsoft.icon': 'ico', 'image/tiff': 'tiff',
  'image/heic': 'heic', 'image/heif': 'heif', 'image/jxl': 'jxl', 'application/pdf': 'pdf', 'text/plain': 'txt',
};

function fileName(url, type, disposition) {
  let name = '';
  const m = /filename\*=UTF-8''([^;]+)|filename="?([^";]+)"?/i.exec(disposition || '');
  if (m) { try { name = decodeURIComponent(m[1] || m[2]); } catch { name = m[1] || m[2]; } }
  if (!name) {
    try {
      const u = new URL(url);
      if (u.protocol !== 'data:' && u.protocol !== 'blob:') name = decodeURIComponent(u.pathname.split('/').filter(Boolean).pop() || '');
      if (!name) name = u.hostname ? u.hostname.replace(/^www\./, '') : '';
    } catch { /* keep empty */ }
  }
  name = name.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, '_').slice(0, 120) || 'download';
  const want = EXT_BY_TYPE[(type || '').split(';')[0].trim().toLowerCase()];
  if (want && !/\.[a-z0-9]{2,5}$/i.test(name)) name += `.${want}`;
  return name;
}

function originPattern(url) {
  try {
    const u = new URL(url);
    return u.protocol === 'http:' || u.protocol === 'https:' ? `${u.origin}/*` : null;
  } catch { return null; }
}

async function readUrl(url) {
  if (/^blob:/i.test(url)) throw new Error('This image only exists inside the page, so Dogubako can\'t read it. Save it first, then drop it on Dogubako');
  const opts = { cache: 'force-cache', referrerPolicy: 'no-referrer' };
  // With permission for the site, cookies come along (images behind a sign-in). Without it,
  // a public CORS image still works, but only when sent without cookies.
  const res = await fetch(url, { ...opts, credentials: 'include' }).catch(() => fetch(url, { ...opts, credentials: 'omit' }));
  if (!res.ok) throw new Error(`The site answered ${res.status}${res.statusText ? ` ${res.statusText}` : ''}`);
  const size = Number(res.headers.get('content-length') || 0);
  if (size > MAX_BYTES) throw new Error('That file is over 128 MB, the most Dogubako takes in the browser');
  const blob = await res.blob();
  if (blob.size > MAX_BYTES) throw new Error('That file is over 128 MB, the most Dogubako takes in the browser');
  const type = (blob.type || res.headers.get('content-type') || '').split(';')[0].trim();
  return { name: fileName(res.url || url, type, res.headers.get('content-disposition')), type, blob };
}

// ---- Delivering to a Dogubako tab ----

const appUrl = () => ext.runtime.getURL(APP_PAGE);

async function appTabs() {
  // Chrome 116+, Edge and Firefox 125+. Without it every action opens a new tab.
  if (!ext.runtime.getContexts) return [];
  const ctx = await ext.runtime.getContexts({ contextTypes: ['TAB'] }).catch(() => []);
  return ctx.filter((c) => c.tabId >= 0 && c.documentUrl?.startsWith(appUrl()));
}

async function focus(tabId, windowId) {
  await ext.tabs.update(tabId, { active: true }).catch(() => {});
  if (windowId !== undefined && windowId >= 0) await ext.windows?.update(windowId, { focused: true }).catch(() => {});
}

async function deliver(id, openerTab) {
  for (const c of await appTabs()) {
    const answer = await ext.runtime.sendMessage({ type: MESSAGE, id, tab: c.tabId }).catch(() => null);
    if (answer?.taken) { await focus(c.tabId, c.windowId); return; }
  }
  const create = { url: `${appUrl()}?handoff=${encodeURIComponent(id)}#/` };
  if (openerTab?.id !== undefined && openerTab.id >= 0) { create.openerTabId = openerTab.id; create.index = openerTab.index + 1; }
  await ext.tabs.create(create).catch(() => ext.tabs.create({ url: create.url }));
}

async function openApp() {
  const [first] = await appTabs();
  if (first) return focus(first.tabId, first.windowId);
  await ext.tabs.create({ url: `${appUrl()}#/` });
}

const newId = () => (crypto.randomUUID ? crypto.randomUUID() : `${Date.now()}-${Math.random().toString(36).slice(2)}`);

/** The work behind one menu click. Exported on globalThis for the end-to-end test. */
async function handle(menuId, info, tab, permission) {
  const item = BY_ID.get(menuId);
  if (!item) return;
  const id = newId();
  const source = info.srcUrl || info.linkUrl || '';
  let record;
  try {
    if (menuId === 'text-open') {
      const text = String(info.selectionText || '');
      record = { files: [{ name: 'selection.txt', type: 'text/plain', blob: new Blob([text], { type: 'text/plain' }) }] };
    } else {
      await permission; // Chrome needs the request to start inside the click; wait for the answer here
      record = { files: [await readUrl(source)], tool: item.tool, params: item.params };
    }
  } catch (e) {
    const why = e instanceof Error ? e.message : String(e);
    const hint = /fetch|NetworkError|CORS/i.test(why) ? 'Dogubako couldn\'t read that file. Allow it to read from this site when asked, or save the file and drop it here' : why;
    record = { files: [], error: hint, source: source.startsWith('data:') ? 'embedded image' : source.slice(0, 200) };
  }
  await put(id, record);
  await deliver(id, tab);
  void sweep();
}
globalThis.__dogubakoHandle = handle;

ext.contextMenus.onClicked.addListener((info, tab) => {
  const item = BY_ID.get(info.menuItemId);
  if (!item) return;
  // Ask for this one site before anything else, while the click still counts as a user gesture.
  // Sites the extension may already read resolve at once without a prompt.
  let pattern = item.id === 'text-open' ? null : originPattern(info.srcUrl || info.linkUrl || '');
  // activeTab already covers a file on the page's own site.
  if (pattern && tab?.url && originPattern(tab.url) === pattern) pattern = null;
  const permission = pattern ? ext.permissions.request({ origins: [pattern] }).catch(() => false) : Promise.resolve(true);
  void handle(info.menuItemId, info, tab, permission);
});

ext.action.onClicked.addListener(() => void openApp());
