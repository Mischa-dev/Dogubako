// @vitest-environment node
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { createRequire } from 'node:module';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { textHandlers } from '../lib/browser/text';
import { ColorSpace, ImageMagick } from '@imagemagick/magick-wasm';
import { File as WasiFile, PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import { imageHandlers } from '../lib/browser/image';
import { loadImageCommand, loadRasterEngine } from '../lib/browser/imageRaster';

const ppm = new File(
  ['P3\n3 2\n255\n255 0 0  0 255 0  0 0 255\n255 255 0  255 0 255  0 255 255\n'],
  'colors.ppm',
);
const ctx = { file: () => ppm };
beforeAll(async () => {
  const require = createRequire(import.meta.url);
  await loadRasterEngine(readFileSync(require.resolve('@imagemagick/magick-wasm/magick.wasm')));
});
it('converts RGB to a CMYK TIFF using the actual browser color-management engine', async () => {
  const { artifacts } = await imageHandlers['image.colorspace'](
    { input: 'local', colorspace: 'CMYK', format: 'auto' },
    ctx,
  );
  expect(artifacts![0].name).toBe('colors-cmyk.tiff');
  const bytes = new Uint8Array(await artifacts![0].blob.arrayBuffer());
  expect(ImageMagick.read(bytes, (img) => [img.width, img.height, img.colorSpace])).toEqual([
    3,
    2,
    ColorSpace.CMYK,
  ]);
});
it('removes metadata in the browser only from JPEG, PNG and WebP images', async () => {
  for (const [id, params] of [
    ['image.metadata', { task: 'remove', input: 'local' }],
    ['image.strip_metadata', { input: ['local'] }],
  ] as const) {
    await expect(textHandlers[id]({ ...params }, ctx)).rejects.toThrow(/JPEG, PNG and WebP/);
  }
});
it('supports an AVIF encode/decode round trip using only the isolated job directory', async () => {
  const job = new PreopenDirectory('/job', new Map());
  const run = await loadImageCommand(job);
  function transcode(input: Uint8Array, format: string) {
    const command = new TextEncoder().encode(JSON.stringify({ format, quality: 90 }));
    job.dir.contents.set('image.json', new WasiFile(command));
    job.dir.contents.set('image.input', new WasiFile(input));
    expect(run()).toBe(0);
    return (job.dir.contents.get('image.output') as WasiFile).data;
  }
  const avif = transcode(new Uint8Array(await ppm.arrayBuffer()), 'avif');
  expect(new TextDecoder().decode(avif.subarray(4, 12))).toContain('ftypavif');
  const png = transcode(avif, 'png');
  expect(ImageMagick.read(png, (img) => [img.width, img.height])).toEqual([3, 2]);
});

const asset = resolve('src/lib/browser/assets/dogubako.wasm');
describe.skipIf(!existsSync(asset))('image tools through the shipped Rust guest', () => {
  const files = new Map<string, File>([
    [
      'sample',
      new File(
        [
          '<svg xmlns="http://www.w3.org/2000/svg" width="380" height="72"><rect width="380" height="72" fill="white"/><text x="8" y="53" fill="black" font-family="DejaVu Sans" font-size="42">DOGUBAKO 42</text></svg>',
        ],
        'sample.svg',
      ),
    ],
  ]);
  const run = (id: string, params: Record<string, unknown>) =>
    textHandlers[id](params, {
      file(ref) {
        const f = files.get(String(ref));
        if (!f) throw new Error('Unknown file');
        return f;
      },
    });
  beforeAll(async () => {
    const require = createRequire(import.meta.url);
    const allowed = new Map([
      ['dogubako.wasm', asset],
      ['seeta-face.bin', resolve('src/lib/browser/assets/seeta-face.bin')],
      ['tesseract-core-lstm.wasm', require.resolve('tesseract.js-core/tesseract-core-lstm.wasm')],
      ['eng.traineddata.gz', require.resolve('@tesseract.js-data/eng/4.0.0_best_int/eng.traineddata.gz')],
    ]);
    vi.stubGlobal('fetch', async (url: string) => {
      const name = String(url).split('?')[0].split('/').pop()!;
      const path = allowed.get(name);
      if (!path) throw new Error('Unexpected network request: ' + url);
      return new Response(readFileSync(path), {
        headers: { 'Content-Type': name.endsWith('.wasm') ? 'application/wasm' : 'application/octet-stream' },
      });
    });
    const converted = (await run('image.svg_to_raster', { input: ['sample'] })).artifacts![0];
    files.set('png', new File([converted.blob], converted.name));
  });
  afterAll(() => vi.unstubAllGlobals());
  it('recognizes real text in the Rust rasterizer output, preserving word bounds and confidence', async () => {
    const { text, data } = await run('image.ocr', { input: 'png', psm: '7' });
    expect(text).toBe('DOGUBAKO 42');
    expect(data).toMatchObject({
      words: 2,
      width: 380,
      height: 72,
      regions: [{ label: 'DOGUBAKO' }, { label: '42' }],
    });
  });
  it('detects faces with the bundled model and keeps manual redactions outside detection', async () => {
    const detected = await run('image.face_detect', { input: 'png' });
    expect(detected.data).toMatchObject({ faces: 0, width: 380, height: 72 });
    const blurred = await run('image.face_blur', {
      input: ['png'],
      mode: 'fill',
      extra_regions: [{ x: 5, y: 5, width: 10, height: 10 }],
    });
    expect(blurred.artifacts).toHaveLength(1);
  });
  it('encodes and decodes a non-native codec through the Rust file workflow', async () => {
    const encoded = (await run('image.convert', { input: ['png'], format: 'avif' })).artifacts![0];
    files.set('avif', new File([encoded.blob], encoded.name));
    expect((await run('image.info', { input: ['avif'] })).data).toMatchObject({ width: 380, height: 72 });
  });
  it('round-trips generated QR and Code 128 barcodes through the matching readers', async () => {
    for (const type of ['barcode', 'qr']) {
      const generated = await run('dev.' + type + '_generate', { text: 'DOGUBAKO42' });
      const png = generated.artifacts!.find((a) => a.name.endsWith('.png'))!;
      files.set('code', new File([png.blob], png.name));
      expect((await run('dev.barcode_read', { input: 'code' })).text).toContain('DOGUBAKO42');
    }
  });
  it('produces valid results for the remaining shared image and design tools', async () => {
    const shared = { input: ['png'] };
    const cases: Record<string, Record<string, unknown>> = {
      'image.resize': { ...shared, width: 48 },
      'image.resize#thumbnail': { ...shared, width: 32, height: 32, fit: 'cover' },
      'image.compress': shared,
      'image.crop': { ...shared, width: 16, height: 16 },
      'image.rotate_flip': shared,
      'image.adjust': shared,
      'image.watermark': shared,
      'image.combine': { input: ['png', 'png'] },
      'image.split': { input: 'png' },
      'image.compare': { input: 'png', other: 'png' },
      'image.contact_sheet': shared,
      'image.sprite_sheet': shared,
      'image.redact': { input: 'png', regions: [{ x: 5, y: 5, width: 10, height: 10 }] },
      'image.denoise': { ...shared, method: 'median' },
      'image.icons': { input: 'png', sizes: ['16', '32'] },
      'image.favicon': { input: 'png' },
      'image.metadata': { input: 'png' },
      'image.strip_metadata': shared,
      'image.svg_optimize': { input: ['sample'] },
      'design.palette': {},
      'design.palette_extract': { input: 'png' },
      'design.contrast': {},
      'design.gradient': { width: 16, height: 16 },
      'design.aspect_ratio': { width: 16, height: 9 },
      'design.canvas_resize': shared,
      'design.compose': { input: 'png', overlay: 'png' },
      'image.info#fast': { ...shared, fast: true },
      'dev.qr_generate#styled': { text: 'DOGUBAKO42', module_style: 'rounded', eye_style: 'rounded' },
    };
    for (const [id, params] of Object.entries(cases)) {
      await expect(Promise.resolve(run(id.split('#')[0], params)), id).resolves.toHaveProperty('data');
    }
    const gif = (await run('image.convert', { ...shared, format: 'gif' })).artifacts![0];
    files.set('gif', new File([gif.blob], gif.name));
    expect((await run('image.gif_frames', { input: 'gif' })).data).toMatchObject({ frames: 1 });
  }, 30000);
});
