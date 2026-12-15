import { afterEach, expect, it, vi } from 'vitest';
import { fetchAsset } from '../lib/browser/fetchAsset';

afterEach(() => vi.unstubAllGlobals());

it('joins the parts of a split engine in order', async () => {
  const parts: Record<string, number[]> = { 'e.wasm.0': [1, 2], 'e.wasm.1': [3], 'e.wasm.2': [4, 5] };
  const fetch = vi.fn(async (url: string) => new Response(new Uint8Array(parts[url])));
  vi.stubGlobal('fetch', fetch);
  expect([...new Uint8Array(await fetchAsset('e.wasm#parts=3', 'engine'))]).toEqual([1, 2, 3, 4, 5]);
  expect(fetch.mock.calls.map(c => c[0])).toEqual(['e.wasm.0', 'e.wasm.1', 'e.wasm.2']);
});

it('fetches an unsplit engine directly and reports failures', async () => {
  vi.stubGlobal('fetch', vi.fn(async (url: string) => url === 'a.wasm' ? new Response(new Uint8Array([7])) : new Response('', { status: 404 })));
  expect([...new Uint8Array(await fetchAsset('a.wasm', 'engine'))]).toEqual([7]);
  await expect(fetchAsset('b.wasm#parts=2', 'media engine')).rejects.toThrow('Could not load the bundled media engine (HTTP 404).');
});
