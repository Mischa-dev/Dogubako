// @vitest-environment node
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { chromium, type Page } from 'playwright-core';
import { expect, it } from 'vitest';

const hash = (value: string) => createHash('sha256').update(value).digest('hex');
const workerSource = () => readFile(new URL('../../scripts/offline-worker.js', import.meta.url), 'utf8');

async function install(page: Page, revision: string) {
  return page.evaluate(async v => {
    const reg = await navigator.serviceWorker.register('./offline-worker.js?v=' + v, { scope: './', updateViaCache: 'none' });
    const worker = [reg.installing, reg.waiting, reg.active].find(w => w && new URL(w.scriptURL).searchParams.get('v') === v)!;
    return new Promise<string>(resolve => {
      const check = () => {
        if (worker.state === 'activated' || worker.state === 'redundant') resolve(worker.state);
      };
      worker.addEventListener('statechange', check);
      check();
    });
  }, revision);
}

it.skipIf(!process.env.CHROMIUM_PATH)('installs atomically, retains the old copy on update failure and serves only browser assets offline', async () => {
  const sw = await workerSource();
  const first = hash('first');
  const second = hash('second');
  let revision = first;
  let mismatch = false;
  let offline = false;
  const mount = '/tools/';
  const server = createServer((req, res) => {
    if (offline) { req.socket.destroy(); return; }
    const path = new URL(req.url!, 'http://localhost').pathname;
    const toolPath = 'assets/tool-' + revision + '.js';
    const enginePath = 'assets/engine-' + revision + '.js';
    res.setHeader('Cache-Control', 'no-store');
    const page = `<!doctype html><title>Edition ${revision}</title><input type="file"><button>Run</button><output></output>
      <script>document.querySelector('button').onclick = async () => {
        const worker = new Worker('./${toolPath}', {type:'module'});
        worker.onmessage = event => { document.querySelector('output').textContent = event.data; worker.terminate(); };
        worker.postMessage(document.querySelector('input').files[0]);
      };</script>`;
    const asset = `onmessage = async event => {
      const result = (await import('./engine-${revision}.js')).default;
      postMessage(result + (event.data ? ' ' + await event.data.text() : ''));
    }`;
    const engine = 'export default ' + JSON.stringify('fixture asset ' + revision);
    const assets = Object.entries({ 'index.html': page, [toolPath]: asset, [enginePath]: engine }).map(([path, value]) =>
      ({ path, bytes: Buffer.byteLength(value), hash: hash(value) }));
    const manifest = { revision, bytes: assets.reduce((n, a) => n + a.bytes, 0), count: assets.length };
    if (path === mount + 'offline-worker.js') {
      res.setHeader('Content-Type', 'application/javascript');
      res.end(sw.replace('__DOGUBAKO_DISTRIBUTION__', JSON.stringify({ manifest, assets })));
    } else if (path === mount || path === mount + 'index.html') {
      res.setHeader('Content-Type', 'text/html');
      res.end(page);
    } else if (path === mount + 'offline.json') {
      res.setHeader('Content-Type', 'application/json');
      res.end(JSON.stringify(manifest));
    } else if (path === mount + enginePath || path === mount + toolPath) {
      res.setHeader('Content-Type', 'application/javascript');
      res.end(mismatch ? 'incomplete' : path === mount + toolPath ? asset : engine);
    }
    else res.writeHead(404).end();
  });
  await new Promise<void>(r => server.listen(0, '127.0.0.1', r));
  const addr = server.address();
  assert(addr && typeof addr !== 'string');
  const url = 'http://127.0.0.1:' + addr.port + mount;
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
  try {
    const context = await browser.newContext();
    const page = await context.newPage();
    await page.goto(url);
    await page.evaluate(() => caches.open('unrelated'));
    expect(await install(page, first)).toBe('activated');
    const runTool = async (expected: string, tab = page) => {
      await tab.getByRole('button', { name: 'Run' }).click();
      await tab.locator('output').filter({ hasText: 'fixture asset ' + expected }).waitFor({ timeout: 5000 });
    };
    revision = second;
    // Reload while the host serves B, disconnect, then load a cold tool from saved edition A.
    await page.goto(url + 'index.html?mode=browser');
    expect(await page.title()).toBe('Edition ' + first);
    expect(await page.evaluate(() => fetch('./offline.json').then(r => r.json()).then(m => m.revision))).toBe(second);
    offline = true;
    await runTool(first);
    offline = false;
    mismatch = true;
    expect(await install(page, second)).toBe('redundant');
    const saved = () => page.evaluate(() => caches.keys());
    expect((await saved()).filter(k => k.endsWith(second))).toHaveLength(0);
    offline = true;
    await page.reload();
    expect(await page.title()).toBe('Edition ' + first);
    await runTool(first);
    expect(await page.evaluate(() => fetch('./api/v1/files').then(() => false, () => true))).toBe(true);
    const serverPage = await page.context().newPage();
    await expect(serverPage.goto(url + '?mode=server')).rejects.toThrow();
    offline = false;
    mismatch = false;
    const oldTab = await context.newPage();
    await oldTab.goto(url);
    await oldTab.locator('input[type=file]').setInputFiles({
      name: 'unsaved.txt', mimeType: 'text/plain', buffer: Buffer.from('preserved input'),
    });
    expect(await install(page, second)).toBe('activated');
    expect(await saved()).toContain('unrelated');
    await serverPage.goto(url + '?mode=server');
    mismatch = true;
    expect(await serverPage.evaluate(v => fetch('./assets/tool-' + v + '.js').then(r => r.text()), second)).toBe('incomplete');
    offline = true;
    const newTab = await context.newPage();
    await newTab.goto(url);
    expect(await newTab.title()).toBe('Edition ' + second);
    await runTool(second, newTab);
    const cdp = await context.newCDPSession(oldTab);
    await cdp.send('ServiceWorker.enable');
    await cdp.send('ServiceWorker.stopAllWorkers');
    await cdp.detach();
    // Both versions start a new module worker offline, even after the service worker restarts.
    expect(await oldTab.title()).toBe('Edition ' + first);
    await runTool(first + ' preserved input', oldTab);
    await page.reload();
    expect(await page.title()).toBe('Edition ' + second);
    await runTool(second);
    expect((await saved()).some(k => k.endsWith(first))).toBe(true);
    await oldTab.close();
    await page.evaluate(() => fetch('./offline.json'));
    await expect.poll(saved).not.toContain('dogubako-offline:' + encodeURIComponent(url) + ':' + first);
    expect(await saved()).toContain('unrelated');
  } finally {
    await browser.close();
    server.closeAllConnections();
    await new Promise<void>(r => server.close(() => r()));
  }
}, 60_000);
