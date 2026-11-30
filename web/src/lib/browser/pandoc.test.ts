// @vitest-environment node
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { afterEach, beforeAll, beforeEach, expect, it, vi } from 'vitest';
import { convertMarkup } from './pandoc';

const require = createRequire(import.meta.url);
let wasm: ArrayBuffer;
beforeAll(async () => {
  wasm = Uint8Array.from(await readFile(join(dirname(require.resolve('pandoc-wasm')), 'pandoc.wasm'))).buffer;
});
beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (!url.endsWith('/pandoc.wasm')) throw new Error('Unexpected external resource ' + url);
    return new Response(wasm);
  }));
});
afterEach(() => { vi.unstubAllGlobals(); });
const ctx = { file: (ref: unknown) => ref as File };

it('converts pasted markup to fragment or standalone HTML using bundled Pandoc', async () => {
  const fragment = await convertMarkup({ text: '# Works', standalone: false }, ctx);
  expect(fragment.text).toBe('<h1 id="works">Works</h1>\n');
  expect(fragment.text_mime).toBe('text/html');
  const full = await convertMarkup({ text: '# Works' }, ctx);
  expect(full.text).toContain('<!DOCTYPE html>');
});

it('round-trips Word files and leaves URLs out of binary documents', async () => {
  const word = await convertMarkup({ text: '# Notes\n\n![diagram](https://outside.invalid/image.png)', to: 'docx' }, ctx);
  expect(word.artifacts![0].name).toBe('document.docx');
  expect(word.artifacts![0].blob.size).toBeGreaterThan(1000);
  const restored = await convertMarkup({ input: [new File([word.artifacts![0].blob], 'Notes.docx')], to: 'plain' }, ctx);
  expect(restored.text).toContain('Notes');
  expect(restored.text).toContain('diagram');
  expect(restored.text).not.toContain('outside.invalid');
});

it('reports unsupported extensions and invalid binary input', async () => {
  await expect(convertMarkup({ input: [new File(['oops'], 'notes.zzz')] }, ctx)).rejects.toMatchObject({ param: 'from' });
  await expect(convertMarkup({ input: [new File(['oops'], 'notes.docx')] }, ctx)).rejects.toMatchObject({ param: 'input' });
});
