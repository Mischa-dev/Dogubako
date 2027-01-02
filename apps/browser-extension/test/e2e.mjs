#!/usr/bin/env node
// End-to-end check of the unpacked Chrome extension in Chromium.
//
//   node apps/browser-extension/test/e2e.mjs [build/browser-extension/chrome] [--shots dir]
//
// Serves a test page with an image and a PDF link, then runs the same code a menu click
// runs (the browser's own right-click menu can't be driven by automation) and checks that
// Dogubako opens the file in the right tool, reuses its tab, converts the image, and
// explains a file it could not read.
import { createServer } from 'node:http';
import { mkdtemp, mkdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createRequire } from 'node:module';
import { deflateSync } from 'node:zlib';

const require = createRequire(import.meta.url);
let chromium;
try { ({ chromium } = require('playwright')); } catch { ({ chromium } = require(resolve('web/node_modules/playwright-core'))); }

const args = process.argv.slice(2);
const shotsAt = args.indexOf('--shots');
const shots = shotsAt >= 0 ? resolve(args[shotsAt + 1]) : null;
const extDir = resolve(args.find((a, i) => !a.startsWith('--') && (shotsAt < 0 || i !== shotsAt + 1)) ?? 'build/browser-extension/chrome');
if (shots) await mkdir(shots, { recursive: true });

// A small real PNG (64x48 gradient), written by hand so the test needs no fixtures.
function png(w, h) {
  const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
  const crc = (buf) => { let c = 0xffffffff; for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
  const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const td = Buffer.concat([Buffer.from(type), data]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([len, td, c]); };
  const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2;
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) { const o = y * (w * 3 + 1) + 1 + x * 3; raw[o] = x * 4; raw[o + 1] = y * 5; raw[o + 2] = 180; }
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}
const image = png(64, 48);

function wav(seconds = 1, rate = 8000) {
  const n = seconds * rate, b = Buffer.alloc(44 + n * 2);
  b.write('RIFF', 0); b.writeUInt32LE(36 + n * 2, 4); b.write('WAVEfmt ', 8); b.writeUInt32LE(16, 16); b.writeUInt16LE(1, 20); b.writeUInt16LE(1, 22);
  b.writeUInt32LE(rate, 24); b.writeUInt32LE(rate * 2, 28); b.writeUInt16LE(2, 32); b.writeUInt16LE(16, 34); b.write('data', 36); b.writeUInt32LE(n * 2, 40);
  for (let i = 0; i < n; i++) b.writeInt16LE(Math.round(8000 * Math.sin((2 * Math.PI * 440 * i) / rate)), 44 + i * 2);
  return b;
}
function pdf() {
  const objs = ['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
    null, '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'];
  const stream = 'BT /F1 18 Tf 20 40 Td (Dogubako) Tj ET';
  objs[3] = `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`;
  let out = '%PDF-1.4\n'; const offs = [];
  objs.forEach((o, i) => { offs.push(out.length); out += `${i + 1} 0 obj\n${o}\nendobj\n`; });
  const xref = out.length;
  out += `xref\n0 ${objs.length + 1}\n0000000000 65535 f \n${offs.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`;
  out += `trailer\n<< /Size ${objs.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return Buffer.from(out, 'latin1');
}
const FILES = { '/photo.png': ['image/png', image], '/tone.wav': ['audio/wav', wav()], '/doc.pdf': ['application/pdf', pdf()] };

const server = createServer((req, res) => {
  const cors = { 'Access-Control-Allow-Origin': '*' };
  if (req.url === '/') { res.writeHead(200, { 'Content-Type': 'text/html' }); res.end('<h1>Test page</h1><img src="/photo.png" width="256"><p><a href="/doc.pdf">A PDF</a></p>'); return; }
  if (FILES[req.url]) { res.writeHead(200, { 'Content-Type': FILES[req.url][0], ...cors }); res.end(FILES[req.url][1]); return; }
  if (req.url === '/private.png') { res.writeHead(200, { 'Content-Type': 'image/png' }); res.end(image); return; } // no CORS, no permission
  res.writeHead(404); res.end();
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const site = `http://127.0.0.1:${server.address().port}`;

const profile = await mkdtemp(join(tmpdir(), 'dgb-ext-'));
const context = await chromium.launchPersistentContext(profile, {
  channel: 'chromium',
  headless: true,
  viewport: { width: 1280, height: 860 },
  args: [`--disable-extensions-except=${extDir}`, `--load-extension=${extDir}`],
});
let failed = false;
const check = (ok, what) => { console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`); if (!ok) failed = true; };
async function runTool(page, what) {
  await page.getByRole('button', { name: /^Run/ }).first().click();
  await page.getByText('Working…').first().waitFor({ timeout: 8000 }).catch(() => {});
  await page.getByText('Working…').first().waitFor({ state: 'hidden', timeout: 240000 });
  const failed = await page.getByText(/That didn’t work|Something went wrong/).count();
  if (failed) console.log((await page.locator('main').innerText()).split('\n').slice(-6).join(' / '));
  check(!failed, what);
}
const shot = async (page, name) => { if (shots) await page.waitForTimeout(500), await page.screenshot({ path: join(shots, `${name}.png`) }); };

try {
  const sw = context.serviceWorkers()[0] ?? await context.waitForEvent('serviceworker', { timeout: 20000 });
  const extId = new URL(sw.url()).host;
  check(!!extId, `extension loaded (${extId})`);
  const appPrefix = `chrome-extension://${extId}/app/index.html`;

  if (shots) {
    const list = await context.newPage();
    await list.goto('chrome://extensions').catch(() => {});
    await shot(list, '0-extensions-page');
    await list.close();
  }
  const web = await context.newPage();
  await web.goto(site);
  const click = (menuId, info) => sw.evaluate(([m, i]) => globalThis.__dogubakoHandle(m, i, undefined, Promise.resolve(true)), [menuId, info]);
  const nextAppPage = () => context.waitForEvent('page', { predicate: (p) => p.url().startsWith(appPrefix), timeout: 30000 });

  // 1. Convert to PNG -> new tab on the Convert Images tool, with the file and format filled in.
  const [app] = await Promise.all([nextAppPage(), click('image-webp', { srcUrl: `${site}/photo.png` })]);
  app.on('console', (m) => { if (process.env.DEBUG || m.type() === 'error') console.log(`  page ${m.type()}: ${m.text().slice(0, 300)}`); });
  app.on('pageerror', (e) => console.log(`  page error: ${e.message}`));
  await app.waitForURL(/#\/tool\/image\.convert/, { timeout: 60000 });
  await app.getByText('photo.png').first().waitFor({ timeout: 60000 });
  check(true, 'Convert to WebP opened Convert Images with photo.png');
  check(!app.url().includes('handoff='), 'handoff id removed from the address');
  const fmt = await app.locator('select, [role="combobox"], [role="radiogroup"]').evaluateAll((els) => els.map((e) => e.value ?? e.textContent).join(' | '));
  check(/webp/i.test(fmt), `output format preset to WebP (${fmt.slice(0, 80)})`);
  await shot(app, '1-convert-tool');

  // Run it and wait for a result.
  const run = app.getByRole('button', { name: /^(Run|Convert)/ }).first();
  await run.click();
  await app.getByText(/\.webp/).first().waitFor({ timeout: 40000 }).catch(async (e) => { console.log((await app.locator("main").innerText()).slice(0, 1500)); throw e; });
  check(true, 'conversion produced a .webp output');
  await shot(app, '2-convert-result');

  // 2. A second action reuses the open Dogubako tab (drop screen asks what to do).
  const before = context.pages().length;
  await click('image-open', { srcUrl: `${site}/photo.png` });
  await app.waitForURL(/#\/open/, { timeout: 30000 });
  check(context.pages().length === before, 'second action reused the open Dogubako tab');
  await app.getByText('photo.png').first().waitFor({ timeout: 30000 });
  await shot(app, '3-drop-screen');

  // 3. Selected text arrives as a text file.
  await click('text-open', { selectionText: 'Hello from a web page' });
  await app.getByText('selection.txt').first().waitFor({ timeout: 30000 });
  check(true, 'selected text opened as selection.txt');
  await shot(app, '4-selected-text');

  // Each engine loads from the extension's own files: OCR (Tesseract), PDF (qpdf), audio (FFmpeg).
  await click('image-ocr', { srcUrl: `${site}/photo.png` });
  await app.waitForURL(/#\/tool\/image\.ocr/, { timeout: 30000 });
  await app.getByText('photo.png').first().waitFor({ timeout: 30000 });
  await runTool(app, 'OCR engine runs inside the extension');
  await click('pdf-compress', { linkUrl: `${site}/doc.pdf` });
  await app.waitForURL(/#\/tool\/pdf\.compress/, { timeout: 30000 });
  await app.getByText('doc.pdf').first().waitFor({ timeout: 30000 });
  await runTool(app, 'PDF engine runs inside the extension (Compress PDF from a link)');
  await shot(app, '5-pdf-compress');
  await click('link-open', { linkUrl: `${site}/tone.wav` });
  await app.waitForURL(/#\/open/, { timeout: 30000 });
  await app.getByText('Convert Audio').first().click();
  await app.waitForURL(/#\/tool\/audio\.convert/, { timeout: 30000 });
  await runTool(app, 'FFmpeg runs inside the extension (Convert Audio)');

  // 4. A file the extension may not read gives a plain explanation instead of failing silently.
  await click('image-png', { srcUrl: `${site}/private.png` });
  const err = app.getByText(/couldn't read that file/i).first();
  await err.waitFor({ timeout: 30000 });
  check(true, 'unreadable file shows an explanation');
  await shot(app, '6-error');

  // 5. Nothing went anywhere but the test site and the extension itself.
  const foreign = [];
  app.on('request', (r) => { if (!/^(chrome-extension|blob|data):/.test(r.url())) foreign.push(r.url()); });
  await app.reload();
  await app.waitForLoadState('networkidle');
  check(foreign.length === 0, `app page made no outside requests${foreign.length ? `: ${foreign.join(', ')}` : ''}`);
  await shot(app, '7-home');
} catch (e) {
  failed = true;
  console.error(e);
  for (const p of context.pages()) if (shots) await p.screenshot({ path: join(shots, `error-${context.pages().indexOf(p)}.png`) }).catch(() => {});
} finally {
  await context.close();
  server.close();
  await rm(profile, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
