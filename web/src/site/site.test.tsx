import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { act, cleanup, fireEvent, render, waitFor } from '@testing-library/react';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { AppProvider, normalizeTool } from '../lib/app';
import { browserCatalog } from '../lib/browserCatalog';
import type { Backend } from '../lib/backend';
import type { Status } from '../lib/types';
import { Shell } from '../Shell';
import { DOC_SLUGS } from './Docs';
import { WAYS } from './ways';

const ids = [...new Set([...Object.keys(JSON.parse(readFileSync('src/lib/browser/assets/wasm-tools.json', 'utf8'))), 'pdf.ocr', 'pdf.convert_markup', 'image.ocr'])];
const tools = browserCatalog(ids).map(normalizeTool);
const uploadFiles = vi.fn(async (f: File[]) => f.map((x, i) => ({ ref: 'local_' + i, name: x.name, size: x.size, mime: x.type })));
const backend = { mode: 'browser', listJobs: async () => [], uploadFiles, fileUrl: () => 'blob:x', artifactUrl: () => '', listFiles: async () => ({ files: [], used: 0, quota: 1 }), unsavedWork: () => ({ files: 0, running: 0 }) } as unknown as Backend;
const status = { instance_name: 'Dogubako Browser', version: '1', mode: 'browser', auth: 'none', setup_required: false, tools: tools.length } as unknown as Status;
const app = () => render(<AppProvider backend={backend} status={status} me={null} tools={tools} categories={null} onSignedOut={() => {}}><Shell /></AppProvider>);
/** Set SITE_HTML to a folder to keep each screen's markup for a look. */
const OUT = process.env.SITE_HTML;
const keep = (name: string, c: Element) => { if (OUT) writeFileSync(`${OUT}/${name}.html`, c.innerHTML); };
const wait = (ms: number) => act(async () => { await new Promise((r) => setTimeout(r, ms)); });
const go = async (h: string) => { await act(async () => { location.hash = h; window.dispatchEvent(new HashChangeEvent('hashchange')); }); await wait(60); };
const has = (c: Element, sel: string) => waitFor(() => expect(c.querySelector(sel)).not.toBeNull(), { timeout: 15000 });
const known = new Set(tools.map((t) => t.id));
let err: ReturnType<typeof vi.spyOn>;
beforeAll(() => { document.documentElement.classList.add('is-site'); if (OUT) mkdirSync(OUT, { recursive: true }); window.matchMedia ??= ((q: string) => ({ matches: /reduce/.test(q), addEventListener() {}, removeEventListener() {} })) as never; });
beforeEach(() => {
  err = vi.spyOn(console, 'error');
  vi.stubGlobal('fetch', vi.fn(async (u: string) => { const p = 'public/' + String(u).replace('./', ''); return existsSync(p) ? new Response(readFileSync(p)) : new Response('', { status: 404 }); }));
});
afterEach(() => { expect(err.mock.calls.map(String)).toEqual([]); cleanup(); location.hash = '#/'; vi.restoreAllMocks(); });

/** Every link leads to a screen that exists. */
function links(root: ParentNode) {
  for (const a of root.querySelectorAll<HTMLAnchorElement>('a[href]')) {
    const h = a.getAttribute('href')!;
    if (/^https?:/.test(h) || h === '#main' || a.dataset.at) continue;
    const [path] = h.replace(/^#\//, '').split('?');
    if (path.startsWith('tool/')) expect(known.has(decodeURIComponent(path.slice(5))), h).toBe(true);
    else if (path.startsWith('docs/')) expect(DOC_SLUGS.has(path.slice(5)), h).toBe(true);
    else expect(['', 'docs', 'mcp', 'pricing', 'download', 'about', 'account', 'passport-photo', 'files', 'history', 'favorites', 'settings'], h).toContain(path);
  }
}

it('the front page is the tools, with no sample files', async () => {
  const { container: c } = app(); await go('#/'); await has(c, '.st-rows a');
  keep('start', c);
  expect(c.querySelectorAll('h1')).toHaveLength(1);
  expect(new Set([...c.querySelectorAll('.st-rows a')].map((a) => a.getAttribute('href'))).size).toBe(tools.length);
  expect(c.textContent).not.toMatch(/no file handy|trip-plan|dune\.jpg|members\.csv|melody/i);
  expect(c.querySelectorAll('.main img')).toHaveLength(0);
  links(c);
  fireEvent.click([...c.querySelectorAll('.st-rail button')].find((b) => b.textContent!.startsWith('Video'))!);
  expect([...c.querySelectorAll('.st-rows a')].every((a) => a.getAttribute('href')!.startsWith('#/tool/video'))).toBe(true);
  // A category shows every match it has in the whole list; other categories never crowd one out.
  const q = c.querySelector('.st-find input')!;
  const found = () => [...c.querySelectorAll('.st-rows a')].map((l) => l.getAttribute('href')!).filter((h) => h.startsWith('#/tool/video')).sort();
  fireEvent.change(q, { target: { value: 'to' } });
  const inVideo = found();
  expect(inVideo.length).toBeGreaterThan(5);
  fireEvent.click(c.querySelector('.st-rail button')!);
  expect(found()).toEqual(inVideo);
  fireEvent.change(q, { target: { value: 'smaller' } });
  expect(c.querySelectorAll('.st-rows a').length).toBeGreaterThan(2);
  fireEvent.change(q, { target: { value: 'uuid' } }); fireEvent.keyDown(q, { key: 'Enter' });
  expect(location.hash).toBe('#/tool/dev.uuid');
});

it('dropping a file asks what to do with it', async () => {
  const { container: c } = app(); await go('#/');
  const e = new Event('drop', { bubbles: true, cancelable: true }) as unknown as { dataTransfer: unknown } & Event;
  Object.assign(e, { dataTransfer: { types: ['Files'], files: [new File(['x'], 'report.pdf', { type: 'application/pdf' })] } });
  await act(async () => { window.dispatchEvent(e); });
  await waitFor(() => expect(location.hash).toMatch(/^#\/open/));
  await go(location.hash); await wait(400);
  expect(c.textContent).toContain('What do you want to do?');
  expect(c.textContent).toContain('report.pdf');
  expect(c.querySelector('.bo-tile')?.textContent).toBe('PDF');
  keep('open', c);
});

it.each(['mcp', 'pricing', 'download', 'account'])('%s opens in place', async (p) => {
  const { container: c } = app(); await go(`#/${p}`); await has(c, '.pg');
  expect(c.querySelectorAll('h1')).toHaveLength(1);
  links(c); keep(p, c);
  if (p === 'pricing') expect(c.textContent).toContain('Dogubako is free.');
});

it('about shows real tools at work and the four ways in', async () => {
  const { container: c } = app(); await go('#/about'); await has(c, '.ab');
  await waitFor(() => expect(c.querySelector('.ab-hex')?.textContent).toBe(createHash('sha256').update('dogubako').digest('hex')));
  keep('about', c); links(c);
  expect(c.querySelectorAll('h1')).toHaveLength(1);
  expect(c.querySelector('.tp-links [aria-current]')?.textContent).toBe('About');
  expect(c.querySelectorAll('.main img')).toHaveLength(0);
  const json = c.querySelector('.ab-live textarea')!;
  expect(c.querySelector('.ab-live pre')!.textContent).toContain('"name": "dogubako"');
  fireEvent.change(json, { target: { value: '{"a":' } });
  expect(c.querySelector('.ab-state')!.textContent).toBe('Not valid JSON yet');
  const ways = () => [...c.querySelectorAll('.ab-ways pre')].map((p) => p.textContent);
  expect(ways()[0]).toBe('dogubako image compress photo.jpg --quality 75 --format webp');
  fireEvent.click([...c.querySelectorAll('.ab-pick button')].find((b) => b.textContent === 'Merge PDFs')!);
  expect(ways()[0]).toBe('dogubako pdf merge cover.pdf lease.pdf -o merged.pdf');
  expect(ways()[1]).toContain('/api/v1/tools/pdf.merge/run');
  expect(ways()[2]).toContain('"tool": "pdf.merge"');
});

it('the passport photo page works with the sample photo', async () => {
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null); // jsdom draws nothing; the maths is in passport.test.ts
  const { container: c } = app(); await go('#/passport-photo'); await has(c, '.pp');
  keep('passport-photo', c); links(c);
  expect(c.querySelectorAll('h1')).toHaveLength(1);
  expect(c.querySelectorAll('.pp-rules tbody tr')).toHaveLength(5);
  const sheet = () => [...c.querySelectorAll<HTMLButtonElement>('.pp-dl .pl-btn')].find((b) => b.textContent === 'Download print sheet')!;
  expect(sheet().disabled).toBe(true);
  fireEvent.click([...c.querySelectorAll('.pp-docs button')].find((b) => b.textContent!.startsWith('Schengen'))!);
  expect(c.querySelector('.pp-note')!.textContent).toMatch(/German passports/);
  expect(c.querySelector('.pp-dims')!.textContent).toBe('35 × 45 mm, head 34.0 mm');
  fireEvent.click([...c.querySelectorAll('button')].find((b) => b.textContent === 'Try it with a sample photo')!);
  await has(c, '.pp-ed');
  expect(sheet().disabled).toBe(false);
  expect(c.querySelector('.pp-checks')!.textContent).toContain('inside the allowed 32–36 mm');
});

it('the four ways in use options the real tools have', () => {
  const real = JSON.parse(readFileSync('../site/public/tools.json', 'utf8')).tools as { id: string; params: { name: string }[] }[];
  for (const [id, way] of Object.entries(WAYS)) {
    const names = real.find((t) => t.id === id)?.params.map((p) => p.name);
    for (const p of way.params) expect(names, `${id} ${p.k}`).toContain(p.k);
  }
});

it('a desktop or server install keeps its own home screen', async () => {
  const desktop = { ...(backend as object), mode: 'desktop', assistantInfo: async () => ({ available: false, enabled: false, provider: null, model: null }) } as unknown as Backend;
  const { container: c } = render(<AppProvider backend={desktop} status={{ ...status, mode: 'desktop' } as Status} me={null} tools={tools} categories={null} onSignedOut={() => {}}><Shell /></AppProvider>);
  await go('#/'); expect(c.querySelector('.sidebar')).not.toBeNull(); expect(c.querySelector('.tp')).toBeNull();
  await go('#/pricing'); expect(c.querySelector('.pg')).toBeNull();
});

it('a tool opens without the old sidebar', async () => {
  const { container: c } = app(); await go('#/tool/image.compress'); await wait(900);
  expect(c.querySelector('.sidebar')).toBeNull(); expect(c.querySelector('.tp-links')).not.toBeNull();
  expect(c.textContent).toContain('Compress Images'); keep('tool', c);
});

it('every documentation page opens and its links lead somewhere', async () => {
  const pages = JSON.parse(readFileSync('src/site/docs-pages.json', 'utf8'));
  expect(Object.keys(pages)).toHaveLength(DOC_SLUGS.size);
  const { container: c } = app();
  for (const s of DOC_SLUGS) {
    await go(`#/docs/${s}`);
    const p = pages[s];
    await waitFor(() => expect(c.querySelector('h1')?.textContent).toBe(p.title));
    links(c.querySelector('.dc-body')!);
    // Lists, code and tables came through as such, not as Markdown left in the text.
    expect(p.html.replace(/<pre>.*?<\/pre>/gs, ''), s).not.toMatch(/\n\s*(?:[-*]|\d+\.) (?=<|\w)|```|<code>sh\n|\|---/);
    for (const a of c.querySelectorAll<HTMLElement>('.dc-text a[data-at]')) expect(c.querySelector(`[id="${a.dataset.at}"]`), `${s} #${a.dataset.at}`).not.toBeNull();
  }
  await go('#/docs/start/install'); await wait(50); keep('docs', c);
  await go('#/docs/nope'); expect(c.querySelector('.dc')).toBeNull();
}, 60000);
