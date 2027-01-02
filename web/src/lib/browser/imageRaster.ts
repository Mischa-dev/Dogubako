/// <reference types="vite/client" />
import {
  ColorProfile,
  ColorSpace,
  ImageMagick,
  MagickColor,
  MagickFormat,
  MagickReadSettings,
  ResourceLimits,
  initializeImageMagick,
} from '@imagemagick/magick-wasm';
import wasmUrl from '@imagemagick/magick-wasm/magick.wasm?url';
import { File as WasiFile, type PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import { invalid, type BrowserArtifact, type BrowserHandler } from './types';

const encoders = {
  png: MagickFormat.Png,
  jpg: MagickFormat.Jpeg,
  webp: MagickFormat.WebP,
  gif: MagickFormat.Gif,
  tiff: MagickFormat.Tiff,
  bmp: MagickFormat.Bmp,
  avif: MagickFormat.Avif,
  jp2: MagickFormat.Jp2,
  jxl: MagickFormat.Jxl,
  psd: MagickFormat.Psd,
};
const colorSpaces = {
  sRGB: ColorSpace.sRGB,
  CMYK: ColorSpace.CMYK,
  Lab: ColorSpace.Lab,
  Gray: ColorSpace.Gray,
  RGB: ColorSpace.RGB,
  HSL: ColorSpace.HSL,
  YCbCr: ColorSpace.YCbCr,
};
const imageMimes: Record<string, string> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  webp: 'image/webp',
  gif: 'image/gif',
  tiff: 'image/tiff',
  bmp: 'image/bmp',
};
let initialized: Promise<void> | undefined;
/** magick-wasm loads only http(s) URLs. The browser extension serves this page from chrome-extension:// or moz-extension://. */
async function rasterSource(source: URL | Uint8Array): Promise<URL | Uint8Array> {
  if (!(source instanceof URL) || source.protocol === 'http:' || source.protocol === 'https:') return source;
  const res = await fetch(source);
  if (!res.ok) throw new Error(`Could not load the image engine (${res.status})`);
  return new Uint8Array(await res.arrayBuffer());
}

export function loadRasterEngine(source: URL | Uint8Array = new URL(wasmUrl, import.meta.url)) {
  return (initialized ??= rasterSource(source).then(initializeImageMagick)
    .then(() => {
      ResourceLimits.width = 65535n;
      ResourceLimits.height = 65535n;
      ResourceLimits.area = 50000000n;
      ResourceLimits.memory = 256n * 1024n * 1024n;
      ResourceLimits.disk = 0n;
      ResourceLimits.listLength = 2000n;
    })
    .catch((error) => {
      initialized = undefined;
      throw error;
    }));
}

const readSettings = () =>
  new MagickReadSettings({ frameCount: 1, backgroundColor: new MagickColor('#00000000') });

/** Narrow synchronous host import for codecs absent from the Rust image crate. All input
 * and output resides in this WASI job. No command, user filename or URL reaches ImageMagick. */
export async function loadImageCommand(job: PreopenDirectory) {
  await loadRasterEngine();
  const dir = job.dir.contents;
  const bytes = (name: string) => {
    const data = dir.get(name);
    if (!(data instanceof WasiFile)) throw new Error('Missing image conversion input.');
    return data.data;
  };
  return () => {
    try {
      const { format, quality } = JSON.parse(new TextDecoder().decode(bytes('image.json')));
      const input = bytes('image.input');
      if (!Object.hasOwn(encoders, format)) throw new Error('Unsupported browser image encoder: ' + format);
      const output = ImageMagick.read(input, readSettings(), (img) => {
        img.autoOrient();
        img.strip();
        img.quality = quality;
        return img.write(encoders[format as keyof typeof encoders], (data) => new Uint8Array(data));
      });
      dir.set('image.output', new WasiFile(output));
      return 0;
    } catch (error) {
      dir.set('image.error', new WasiFile(new TextEncoder().encode(String(error))));
      return 1;
    } finally {
      dir.delete('image.input');
    }
  };
}

/** This native tool calls ImageMagick directly, including its ICC profile transforms. */
export const convertColorSpace: BrowserHandler = async (params, ctx) => {
  await loadRasterEngine();
  const cs = String(params.colorspace ?? 'CMYK');
  if (!Object.hasOwn(colorSpaces, cs)) invalid('colorspace', 'Unknown color space.');
  const profile = params.profile
    ? new ColorProfile(new Uint8Array(await ctx.file(params.profile).arrayBuffer()))
    : undefined;
  const artifacts: BrowserArtifact[] = [];
  const refs = Array.isArray(params.input) ? params.input : [params.input];
  if (!refs.length) invalid('input', 'Choose one or more images.');
  for (const ref of refs) {
    const file = ctx.file(ref),
      bytes = new Uint8Array(await file.arrayBuffer());
    const extension = file.name
      .split('.')
      .pop()!
      .toLowerCase()
      .replace(/^jpeg$/, 'jpg')
      .replace(/^tif$/, 'tiff');
    let format = String(params.format ?? 'auto');
    if (format === 'auto') {
      if (cs === 'CMYK' && extension === 'jpg') format = 'jpg';
      else if (['CMYK', 'Lab', 'HSL', 'YCbCr'].includes(cs)) format = 'tiff';
      else format = ['png', 'jpg', 'tiff', 'webp'].includes(extension) ? extension : 'png';
    } else if (format === 'same') format = Object.hasOwn(imageMimes, extension) ? extension : 'png';
    if (cs === 'CMYK' && format === 'png') invalid('format', 'PNG cannot store CMYK. Choose TIFF or JPEG.');
    if (!Object.hasOwn(imageMimes, format)) invalid('format', 'Choose a supported image format.');
    const settings = readSettings();
    if (extension === 'tga') settings.format = MagickFormat.Tga;
    artifacts.push(
      ImageMagick.read(bytes, settings, (img) => {
        img.autoOrient();
        if (profile) {
          if (img.getColorProfile()) {
            if (!img.transformColorSpace(profile))
              invalid('profile', 'Could not convert to this ICC profile.');
          } else img.setProfile(profile);
        } else img.colorSpace = colorSpaces[cs as keyof typeof colorSpaces];
        img.quality = Number(params.quality ?? 85);
        const name = file.name.replace(/\.[^./]+$/, '') + '-' + cs.toLowerCase() + '.' + format;
        return img.write(encoders[format as keyof typeof encoders], (data) => ({
          name,
          blob: new Blob([new Uint8Array(data)], { type: imageMimes[format] }),
        }));
      }),
    );
  }
  return { artifacts };
};
