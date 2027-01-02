/// <reference types="vite/client" />
import { File as WasiFile, OpenFile, PreopenDirectory, WASI } from '@bjorn3/browser_wasi_shim';
import { mountFolders, SelectedFile } from './folders';
import type { Inode } from '@bjorn3/browser_wasi_shim';
import type { ToolInfo } from '../types';
import type { BrowserArtifact, BrowserContext, BrowserHandlers, BrowserResult } from './types';
import wasmTools from './assets/wasm-tools.json';
import toolAliases from '../tool-aliases.json';
import { engineUsage } from './usage';

// A normal native frontend build can omit the generated engine. Vite gives the
// asset a content hash and resolves it relative to the worker on static hosts.
const assets = import.meta.glob<string>('./assets/dogubako.wasm', { eager: true, query: '?url', import: 'default' });
const decoder = new TextDecoder();
const encoder = new TextEncoder();
let compiled: Promise<WebAssembly.Module> | undefined;

/** Reuse a module another worker already compiled. */
export function provideEngine(module: WebAssembly.Module) {
  compiled ??= Promise.resolve(module);
}

export async function loadEngine() {
  if (!compiled) {
    compiled = (async () => {
      const url = assets['./assets/dogubako.wasm'];
      if (!url) throw new Error('This build is missing the browser engine. Build the standalone browser application.');
      // Static hosts cap file sizes, so the build may split the engine into parts.
      if (/#(?:.*&)?parts=\d+/.test(url)) {
        const { fetchAsset } = await import('./fetchAsset');
        return WebAssembly.compile(await fetchAsset(url, 'browser engine'));
      }
      const response = await fetch(url);
      if (!response.ok) throw new Error('Could not load the browser engine (' + response.status + ')');
      // Some static hosts serve .wasm as application/octet-stream.
      if (response.headers.get('content-type')?.split(';')[0].trim() === 'application/wasm') {
        return WebAssembly.compileStreaming(response);
      }
      return WebAssembly.compile(await response.arrayBuffer());
    })().catch(err => { compiled = undefined; throw err; });
  }
  return compiled;
}

interface RustArtifact {
  path: string;
  name: string;
  mime: string;
  label?: string;
  rel_path?: string;
}

async function runRust(
  id: string, fileFields: string[], params: Record<string, unknown>, ctx: BrowserContext,
): Promise<BrowserResult> {
  const input = new Map<string, Inode>();
  const files: Record<string, { name: string; slot: number }> = Object.create(null);
  for (const field of fileFields) {
    const value = params[field];
    if (value == null || value === '') continue;
    for (const ref of Array.isArray(value) ? value : [value]) {
      if (typeof ref !== 'string' || Object.hasOwn(files, ref)) continue;
      const chosen = ctx.file(ref);
      const slot = input.size;
      const extension = chosen.name.match(/\.[a-zA-Z0-9]{1,12}$/u)?.[0] ?? '';
      const bytes = new Uint8Array(await chosen.arrayBuffer());
      input.set(slot + extension, new SelectedFile(bytes.buffer, chosen.lastModified));
      files[ref] = { name: chosen.name, slot };
    }
  }
  const folders = ctx.folders?.size ? await mountFolders(ctx.folders,
    Array.from(input.values()).reduce((size, node) => size + (node instanceof WasiFile ? node.data.length : 0), 0)) : undefined;
  const request = encoder.encode(JSON.stringify({
    id, params: { ...params, ...folders?.paths }, files, roots: Object.values(folders?.paths ?? {}),
  }));
  const job = new PreopenDirectory('/job', new Map([['request.json', new WasiFile(request, { readonly: true })]]));
  if (id === 'image.face_detect' || id === 'image.face_blur') {
    engineUsage.heavy = true;
    const models = import.meta.glob<string>('./assets/seeta-face.bin', { eager: true, query: '?url', import: 'default' });
    const modelUrl = models['./assets/seeta-face.bin'];
    if (!modelUrl) throw new Error('The standalone build is missing its face detection model.');
    const response = await fetch(modelUrl);
    if (!response.ok) throw new Error('Could not load the bundled face detection model.');
    job.dir.contents.set('seeta-face.bin', new WasiFile(await response.arrayBuffer(), { readonly: true }));
  }
  const inputs = new PreopenDirectory('/input', input);
  const tmp = new PreopenDirectory('/tmp', new Map());
  const output = new PreopenDirectory('/output', new Map());
  const stdio = () => new OpenFile(new WasiFile([]));
  const wasi = new WASI(['dogubako'], [], [
    stdio(), stdio(), stdio(), job,
    inputs, output, tmp, ...(folders ? [folders.mount] : []),
  ], { debug: false });
  // rand/getrandom must use the browser's CSPRNG, including for large requests.
  // The shim also supports hosts without Web Crypto via Math.random; exclude those.
  if (!globalThis.crypto?.getRandomValues) throw new Error('Web Crypto is required for the Rust browser engine.');
  const needsVad = ['speech.vad', 'speech.extract_segments', 'speech.split_by_speech'].includes(id);
  const usesMedia = id.startsWith('video.') || id.startsWith('audio.') || needsVad;
  // PDF rendering, images and text run inside the Rust engine (hayro).
  if (['pdf.to_images', 'pdf.extract_text', 'pdf.compare_text', 'pdf.extract_images'].includes(id)) engineUsage.heavy = true;
  const imageJob = /^(image\.|design\.|dev\.(qr|barcode)_)/.test(id) && fileFields.length > 0;
  if (usesMedia || imageJob || id === 'image.ocr') engineUsage.heavy = true;
  const runMedia = usesMedia
    ? await (await import('./ffmpeg')).loadMediaCommand({ job, input: inputs, output, tmp })
    : () => { throw new Error('This tool cannot invoke FFmpeg.'); };
  const runImage = imageJob ? await (await import('./imageRaster')).loadImageCommand(job)
    : () => { throw new Error('This tool cannot invoke image codecs.'); };
  const runOcr = id === 'image.ocr' ? await (await import('./ocr')).loadOcrCommand(job)
    : () => { throw new Error('This tool cannot invoke Tesseract.'); };
  function reportProgress(fraction: number, ptr: number, length: number) {
    if (!ctx.onProgress) return;
    const buffer = wasi.inst.exports.memory.buffer;
    const message = length ? decoder.decode(new Uint8Array(buffer, ptr, length)) : undefined;
    ctx.onProgress({ progress: fraction < 0 ? undefined : fraction, message });
  }
  const instance = await WebAssembly.instantiate(await loadEngine(), {
    wasi_snapshot_preview1: wasi.wasiImport,
    dogubako: { report_progress: reportProgress, run_ocr: runOcr, run_image: runImage, run_media: runMedia },
  });
  const status = wasi.start(instance as Parameters<WASI['start']>[0]);
  const result = job.dir.contents.get('result.json');
  if (status !== 0 || !(result instanceof WasiFile)) throw new Error('The browser engine stopped before returning a result.');
  const reply = JSON.parse(decoder.decode(result.data));
  if (reply.error) throw Object.assign(new Error(reply.error.message || reply.message), reply.error);
  const artifacts: BrowserArtifact[] = (reply.output.artifacts as RustArtifact[]).map(({ name, path, mime, label, rel_path }) => {
    const file = output.dir.contents.get(path.slice('/output/'.length));
    if (!path.startsWith('/output/') || !(file instanceof WasiFile)) throw new Error('The browser engine returned a missing file.');
    return { name, blob: new Blob([new Uint8Array(file.data)], { type: mime }), label, rel_path };
  });
  return { ...reply.output, artifacts };
}

/** Tools implemented entirely by the core Rust engine (plus engines it loads on demand). */
export const rustTools = new Set(Object.keys(wasmTools));

export const textHandlers: BrowserHandlers = Object.fromEntries(
  Object.entries(wasmTools).map(([id, fields]) => [
    id, (params: Record<string, unknown>, ctx: BrowserContext) => runRust(id, fields, params, ctx),
  ]),
);

// Retired ids keep working, as they do natively: the Rust engine turns them
// into their replacement (a task of a merged tool, or the tool that absorbed
// them), whose file fields are the ones to read.
const tools: Record<string, string[]> = wasmTools;
for (const [old, { id }] of Object.entries(toolAliases as Record<string, { id: string }>)) {
  const fields = tools[id];
  if (fields && !Object.hasOwn(tools, old)) {
    textHandlers[old] = (params, ctx) => runRust(old, fields, params, ctx);
  }
}

// Removing metadata in the browser handles JPEG, PNG and WebP only (the old
// Remove Metadata tool's file picker allowed just those). The merged Image
// Metadata tool accepts every image for viewing, so the Remove task checks here.
const STRIP_TYPES = /^image\/(jpeg|png|webp)$/u;
const STRIP_EXTENSIONS = /\.(jpe?g|png|webp)$/iu;
for (const id of ['image.metadata', 'image.strip_metadata']) {
  const run = textHandlers[id];
  if (!run) continue;
  textHandlers[id] = async (params, ctx) => {
    if (id === 'image.strip_metadata' || params.task === 'remove') {
      const refs = ([] as unknown[]).concat(params.input ?? []);
      for (const ref of refs) {
        const file = ctx.file(ref);
        if (!STRIP_TYPES.test(file.type) && !STRIP_EXTENSIONS.test(file.name)) {
          throw new Error('Removing metadata in the browser works on JPEG, PNG and WebP images. Use the desktop app or a server for other formats.');
        }
      }
    }
    return run(params, ctx);
  };
}

export function refineText(tool: ToolInfo): ToolInfo {
  if (tool.id !== 'text.extract') return tool;
  return {
    ...tool,
    description: 'Extract plain text from text, HTML, Office and OpenDocument files, EPUB, RTF and PDF.',
  };
}
