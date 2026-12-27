// Run the production UI from a read-only static host mounted below the domain root.
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { extname, resolve, sep } from 'node:path';
import { chromium, firefox, webkit } from 'playwright-core';
import { smokeFolders } from './smoke-folders.mjs';

const dist = fileURLToPath(new URL('../dist-browser/', import.meta.url));
const mount = '/toolbox/';
const violations = [];
// Serve the same headers a Cloudflare Pages or Netlify deployment applies from _headers.
const hostHeaders = Object.fromEntries((await readFile(dist + '_headers', 'utf8')).split('\n')
  .filter(line => /^\s+\S+:/.test(line)).map(line => line.trim().split(/:\s(.*)/s).slice(0, 2)));
const mime = { '.html': 'text/html', '.js': 'application/javascript', '.wasm': 'application/wasm', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml' };
const server = createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (req.method !== 'GET' || !url.pathname.startsWith(mount) || url.pathname.startsWith(mount + 'api/')) {
    violations.push(req.method + ' ' + url.pathname);
    res.writeHead(403).end();
    return;
  }
  const path = resolve(dist, decodeURIComponent(url.pathname.slice(mount.length)) || 'index.html');
  if (!path.startsWith(resolve(dist) + sep)) return res.writeHead(403).end();
  try {
    const bytes = await readFile(path);
    res.writeHead(200, { ...hostHeaders, 'Content-Type': mime[extname(path)] || 'application/octet-stream' }).end(bytes);
  } catch {
    violations.push('Missing ' + url.pathname);
    res.writeHead(404).end();
  }
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const origin = 'http://127.0.0.1:' + server.address().port;
let browser;
try {
  const engine = { chromium, firefox, webkit }[process.env.TEST_BROWSER || 'chromium'];
  assert.ok(engine, 'Use chromium, firefox or webkit for TEST_BROWSER');
  browser = await engine.launch({ executablePath: engine === chromium ? process.env.CHROMIUM_PATH : undefined });
  const context = await browser.newContext();
  await context.route(/^https?:/, async route => {
    if (new URL(route.request().url()).origin === origin) return route.continue();
    violations.push(route.request().url());
    return route.abort();
  });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (/Content.Security.Policy/i.test(m.text())) errors.push(m.text()); });
  page.setDefaultTimeout(30000);
  const url = origin + mount;
  await page.goto(url + '#/tool/text.case');
  const fillText = value => page.locator('[data-param="text"] textarea').fill(value);
  const run = () => page.getByRole('button', { name: /^Run( now)?$/ }).click();
  await fillText('Browser smoke');
  await run();
  await page.getByLabel('Output text', { exact: true }).filter({ hasText: 'BROWSER SMOKE' }).waitFor();

  // QR goes through the actual form, job, Blob, and native browser download paths.
  await page.goto(url + '#/tool/dev.qr_generate');
  await fillText('Dogubako local QR');
  await run();
  const all = page.getByRole('button', { name: 'Download all (.zip)' });
  await all.waitFor();
  const [download] = await Promise.all([page.waitForEvent('download'), all.click()]);
  assert.equal(download.suggestedFilename(), 'dogubako-output.zip');
  const zip = await readFile(await download.path());
  assert.equal(zip.readUInt32LE(0), 0x04034b50);
  assert.ok(zip.includes(Buffer.from('qr-code.svg')));
  assert.ok(zip.includes(Buffer.from('qr-code.png')));

  // Reopen a generated artifact in another local tool without downloading and re-uploading.
  await page.goto(url + '#/files');
  await page.getByRole('button', { name: 'Use qr-code.png in a tool' }).first().click();
  await page.getByRole('textbox', { name: 'Search compatible tools' }).fill('QR & Barcode Reader');
  await page.getByRole('button', { name: /QR & Barcode Reader/i }).click();
  await run();
  await page.getByText('Dogubako local QR', { exact: true }).first().waitFor();

  await page.goto(url + '#/tool/pdf.convert_markup');
  await fillText('# Local document');
  await run();
  await page.frameLocator('iframe[title="Rendered output preview"]').getByRole('heading', { name: 'Local document' }).waitFor();

  // The site around the tools: every screen opens in place and fits a desktop and a phone.
  for (const [width, height] of [[1280, 800], [390, 844]]) {
    await page.setViewportSize({ width, height });
    for (const [path, title] of [['', 'File tools that run on your device'], ['about', 'The file tools you keep googling, in one app.'], ['docs/start/install', /install/i], ['mcp', /MCP|AI/], ['pricing', 'Pricing'], ['download', 'Download'], ['account', 'Account']]) {
      await page.goto(url + '#/' + path);
      await page.getByRole('heading', { level: 1, name: title }).waitFor();
      const spill = await page.evaluate(() => { const m = document.querySelector('#main'); return Math.max(document.documentElement.scrollWidth - innerWidth, m.scrollWidth - m.clientWidth); });
      assert.ok(spill <= 1, `#/${path} is ${spill}px too wide at ${width}px`);
    }
  }
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.goto(url + '#/about');
  await page.getByLabel('Type anything').fill('abc');
  await page.getByText('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad').waitFor();

  if (engine === chromium) await smokeFolders(page, url);
  await page.goto(url + '#/history');
  await page.getByText('Change Case', { exact: true }).last().waitFor();
  const qrRun = page.locator('.history-item').filter({ hasText: 'QR Code Generator' });
  await qrRun.filter({ hasText: 'succeeded' }).getByText('2 files', { exact: true }).waitFor();
  const documentRun = page.locator('.history-item').filter({ hasText: 'Convert Markup Documents' });
  await documentRun.getByRole('button', { name: 'Delete run' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click();
  await documentRun.getByText('1 file', { exact: true }).waitFor();
  await documentRun.getByRole('button', { name: 'Delete run' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Delete', exact: true }).click();
  await documentRun.waitFor({ state: 'detached' });
  await page.reload();
  await page.getByText('No runs yet', { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  assert.deepEqual(violations, []);
  console.log('Static browser UI passed: text, QR/ZIP download, file reuse, Pandoc, history, reload; zero backend or external requests.');
} finally {
  await browser?.close();
  await new Promise(r => server.close(r));
}
