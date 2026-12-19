// @vitest-environment node
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import coreUrl from 'tesseract.js-core/tesseract-core-lstm.wasm?url';
import modelUrl from '@tesseract.js-data/eng/4.0.0_best_int/eng.traineddata.gz?url';
import { documentsHandlers } from './documents';
import { textHandlers } from './text';

const require = createRequire(import.meta.url);
const guest = 'src/lib/browser/assets/dogubako.wasm';
const fetched: string[] = [];
describe.skipIf(!existsSync(guest))('PDF OCR with bundled engines and English model', () => {
  beforeAll(() => {
    const assets = new Map([
      [coreUrl, require.resolve('tesseract.js-core/tesseract-core-lstm.wasm')],
      [modelUrl, require.resolve('@tesseract.js-data/eng/4.0.0_best_int/eng.traineddata.gz')],
    ]);
    vi.stubGlobal('fetch', async (url: string) => {
      fetched.push(url);
      const path = url.endsWith('/dogubako.wasm') ? guest : assets.get(url);
      if (!path) throw new Error('Unexpected network request: ' + url);
      return new Response(new Uint8Array(readFileSync(path)));
    });
  });
  afterAll(() => vi.unstubAllGlobals());
  it('round-trips a scan through OCR to plain text and a searchable PDF', async () => {
    // Source contains pixels only. Text extracted below must come from OCR.
    const png = new File([Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAccAAACCAQAAAAAbZT50AAACe0lEQVR4nO2Xv3LUMBCHP/k8wUVmTmUqzh2UKVOERMPQ8wjkEXiA/BFJZpLHCO8BjIEUlCkpHYYipW8mhcg4XoroTrI5F0lBpV/j00rf7mq90viU8DRJ9kQQEpnIRCYykYlM5JPJDwbmuj/1JwfUOCpyLdIxFbFK5ES6mYg0zERqRBwzdyRnbir1bsXEzeTMwkxEuoeYd9wiViyHC4e/4QLDDTdjIXMA3O5ruun122C/hxP3glr8AmoAmuE+m+od7eZ6tIfKyvpaw3eqpW0iLQ6OGqkDeY22zkyQ5TfO1kWnleOUTQDayEMv5jeKqrFYdNhFW7IvBQUAxm+rHZI5OQpMZG8wGLQnFjJD0kL9C+heWm9XzkHXlX7YYf1zQBb/9pLFUi5Hpc86WAbEikI8aFG66CsxAxANzSXAm+BkDtIaP9K+dtr2SVb0p4FQ6VXqZ+uyemTdIdyrgqIaIbGsVuFrE72jPtnEjdnTJ/8MOfVJNXYccwwTcfHyx94JIac+WeNGiJ8+qbGY2ViJlhMuMsX6rPZHYi4U5jMA1SB6u7/kcgrzvPIjNV+RxuO0MyCdPz5n8iUsstHLW6ockBbK54RWAc4LyLIaqDiHY2+WAdnSIsRHTKCioqHtXwp6QO7gjLYcaabe3um85lQ5HLUQ1dT2yRmNLar7yHdbZo0U7HOVNV0I5K+GQGrzkfzqtgs+f6Bu7zSvMOq2DWWJlIGorPh6TDbXpqTgWpWgTMVBUVKqnIPCAHCv8viYPcRcYx1llQ0eJ7BHxQYbmLgls8EvZTfh/VoLi67Zho0JPGOPrcmqZFHpP28iE5nIRCYykYlMZCITmchEJvI/kH8BuZjT5xIAchoAAAAASUVORK5CYII=', 'base64')], 'scan.png');
    const imagePdf = await textHandlers['pdf.from_images']({ input: ['png'], dpi: 100 }, { file: () => png });
    const doc = new File([imagePdf.artifacts![0].blob], 'scan.pdf');
    const ctx = { file: () => doc };
    const onlyText = await documentsHandlers['pdf.ocr']({ input: ['doc'], output: 'text', dpi: 150 }, ctx);
    expect(onlyText.text).toContain('LOCAL DOCUMENT');
    expect(onlyText.artifacts![0].name).toBe('scan-ocr.txt');
    const searchable = await documentsHandlers['pdf.ocr']({ input: ['doc'], dpi: 150, image_format: 'jpeg' }, ctx);
    expect(searchable.data).toEqual({ pages: 1, languages: 'eng' });
    const annotated = new File([searchable.artifacts![0].blob], 'searchable.pdf');
    const recovered = await textHandlers['pdf.extract_text']({ input: ['doc'] }, { file: () => annotated });
    expect(recovered.text).toMatch(/LOCAL\s+DOCUMENT/);
    // Two pages: the per-page OCR PDFs are joined by the Rust engine, not qpdf.
    const twice = await textHandlers['pdf.merge']({ input: ['a', 'b'] }, { file: () => doc });
    const twoPages = new File([twice.artifacts![0].blob], 'two.pdf');
    const joined = await documentsHandlers['pdf.ocr']({ input: ['doc'], dpi: 150, image_format: 'jpeg' }, { file: () => twoPages });
    expect(joined.data).toEqual({ pages: 2, languages: 'eng' });
    const both = await textHandlers['pdf.extract_text']({ input: ['doc'] }, { file: () => new File([joined.artifacts![0].blob], 'j.pdf') });
    expect(both.text!.match(/LOCAL\s+DOCUMENT/g)).toHaveLength(2);
  }, 30000);
  it('renders pages in the Rust engine without loading another engine', async () => {
    const png = await textHandlers['pdf.from_images'](
      { input: ['png'], dpi: 72 },
      { file: () => new File([Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAECAIAAAA8r+mnAAAAFElEQVR4nGM8ISfHgA0wYRUlSwIAZiYBDHImCC4AAAAASUVORK5CYII=', 'base64')], 'dot.png') },
    );
    const doc = new File([png.artifacts![0].blob], 'dot.pdf');
    fetched.length = 0;
    const tiff = await textHandlers['pdf.to_images']({ input: ['doc'], format: 'tiff', dpi: 72 }, { file: () => doc });
    expect(tiff.artifacts![0].name).toMatch(/\.tif$/);
    const bytes = new Uint8Array(await tiff.artifacts![0].blob.arrayBuffer());
    expect([...bytes.subarray(0, 2)]).toEqual([0x49, 0x49]);
    const clear = await textHandlers['pdf.to_images']({ input: ['doc'], dpi: 72, transparent: true }, { file: () => doc });
    const pngBytes = new Uint8Array(await clear.artifacts![0].blob.arrayBuffer());
    // PNG colour type 6: RGBA, so the page background can be transparent.
    expect(pngBytes[25]).toBe(6);
    expect(fetched.filter(url => !url.endsWith('/dogubako.wasm'))).toEqual([]);
  });
});
