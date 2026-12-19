// @vitest-environment node
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { Directory, File as WasiFile, PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import { afterEach, expect, it, vi } from 'vitest';
import { preparePoppler } from '../lib/browser/pdfExtras';
import { browserCatalog } from '../lib/browserCatalog';
import { refine } from '../lib/browser/registry';
import { wasmUrl, fontUrls } from 'virtual:dogubako-poppler';

const root = dirname(createRequire(import.meta.url).resolve('@ai-ecoverse/wasm-poppler/package.json'));
const encoder = new TextEncoder();
const decoder = new TextDecoder();
afterEach(() => vi.unstubAllGlobals());

function samplePdf() {
  const content = 'BT /F1 12 Tf 10 30 Td (Dogubako) Tj ET q 24 0 0 12 36 24 cm /Im0 Do Q';
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 144 72] /Resources << /Font << /F1 4 0 R >> /XObject << /Im0 6 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    '<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length 13 >>\nstream\nff000000ff00>\nendstream',
  ];
  let pdf = '%PDF-1.4\n';
  let xref = '0000000000 65535 f \n';
  for (const [i, obj] of objects.entries()) {
    xref += pdf.length.toString().padStart(10, '0') + ' 00000 n \n';
    pdf += `${i + 1} 0 obj\n${obj}\nendobj\n`;
  }
  return encoder.encode(pdf + `xref\n0 ${objects.length + 1}\n${xref}trailer\n<< /Root 1 0 R /Size ${objects.length + 1} >>\nstartxref\n${pdf.length}\n%%EOF\n`);
}

it('extracts exact text bytes and renders a page using only the bundled Poppler and fonts', async () => {
  const assets = new Map([[wasmUrl, join(root, 'bin/poppler-multicall.wasm')],
    ...Object.entries(fontUrls).map(([name, url]) => [url, join(root, 'share/fonts', name)] as [string, string])]);
  vi.stubGlobal('fetch', async (url: string) => {
    const path = assets.get(url);
    if (!path) throw Error('Unexpected asset request: ' + url);
    return new Response(new Uint8Array(await readFile(path)));
  });
  const input = new PreopenDirectory('/input', new Map([['0', new WasiFile(samplePdf())]]));
  const job = new PreopenDirectory('/job', new Map());
  const out = new PreopenDirectory('/output', new Map());
  const raster = new Directory(new Map());
  const tmp = new PreopenDirectory('/tmp', new Map([['r0', raster]]));
  const run = await preparePoppler('pdf.to_images', input, out, tmp, job);
  const exec = (program: string, args: string[]) => {
    job.dir.contents.set('poppler.json', new WasiFile(encoder.encode(JSON.stringify({ program, args }))));
    expect(run()).toBe(0);
    return decoder.decode((job.dir.contents.get('poppler.stdout') as WasiFile).data);
  };
  expect(exec('pdfinfo', ['/input/0'])).toMatch(/Pages:\s+1/);
  expect(exec('pdftotext', ['-layout', '-enc', 'UTF-8', '/input/0', '-'])).toMatch(/^Dogubako\s+\f$/);
  expect(exec('pdffonts', ['/input/0'])).toContain('Helvetica');
  exec('pdfimages', ['-all', '-p', '/input/0', '/tmp/r0/img']);
  const embedded = [...raster.contents].find(([name]) => name.startsWith('img-') && name.endsWith('.png'))!;
  const extracted = (embedded[1] as WasiFile).data;
  const dimensions = new DataView(extracted.buffer, extracted.byteOffset);
  expect([dimensions.getUint32(16), dimensions.getUint32(20)]).toEqual([2, 1]);
  exec('pdftoppm', ['-png', '-singlefile', '-r', '72', '/input/0', '/tmp/r0/page']);
  const png = (raster.contents.get('page.png') as WasiFile).data;
  expect([...png.subarray(0, 4)]).toEqual([137, 80, 78, 71]);
  const view = new DataView(png.buffer, png.byteOffset);
  expect([view.getUint32(16), view.getUint32(20)]).toEqual([144, 72]);
});

it('offers every native format and transparency now that pages render in the Rust engine', () => {
  const tool = refine(browserCatalog(['pdf.to_images'])[0]);
  const format = tool.params.find(p => p.name === 'format');
  expect(format?.type === 'enum' && format.options.map(o => o.value)).toEqual(['png', 'jpeg', 'tiff']);
  expect(tool.params.find(p => p.name === 'transparent')?.unavailable).toBeFalsy();
});
