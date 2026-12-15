/// <reference types="vite/client" />
import createCore, { type Core } from 'tesseract.js-core/tesseract-core-lstm.js';
import wasmUrl from 'tesseract.js-core/tesseract-core-lstm.wasm?url';
import modelUrl from '@tesseract.js-data/eng/4.0.0_best_int/eng.traineddata.gz?url';
import { gunzipSync } from 'fflate';
import { File as WasiFile, type PreopenDirectory } from '@bjorn3/browser_wasi_shim';

const tsvHeader =
  'level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n';
const encoder = new TextEncoder();
let loaded: Promise<Core> | undefined;

async function asset(url: string) {
  const response = await fetch(url);
  if (!response.ok) throw new Error('Could not load the bundled English OCR assets.');
  return new Uint8Array(await response.arrayBuffer());
}
async function load() {
  return (loaded ??= Promise.all([asset(wasmUrl), asset(modelUrl)])
    .then(async ([wasmBinary, model]) => {
      const core = await createCore({ wasmBinary });
      core.FS.writeFile(
        'eng.traineddata',
        model[0] === 0x1f && model[1] === 0x8b ? gunzipSync(model) : model,
      );
      return core;
    })
    .catch((err) => {
      loaded = undefined;
      throw err;
    }));
}
type OcrOptions = { dpi?: number; pdf?: boolean };

function recognize(core: Core, bytes: Uint8Array, psm: number, opts: OcrOptions) {
  const api = new core.TessBaseAPI();
  try {
    if (api.Init(null, 'eng', 1) !== 0) throw new Error('Could not initialize the English OCR model.');
    if (![3, 4, 6, 7, 8, 11].includes(psm)) throw new Error('Unsupported browser page segmentation mode.');
    api.SetVariable('tessedit_pageseg_mode', String(psm));
    if (opts.dpi) api.SetVariable('user_defined_dpi', String(opts.dpi));
    core.FS.writeFile('/input', bytes);
    if (api.SetImageFile(1, 0) !== 0 || api.Recognize(null) !== 0)
      throw new Error('Tesseract could not recognize the input image.');
    let pdf: Uint8Array | undefined;
    if (opts.pdf) {
      const renderer = new core.TessPDFRenderer('page', '/', false);
      try {
        if (!renderer.BeginDocument('OCR') || !renderer.AddImage(api) || !renderer.EndDocument())
          throw new Error('Could not create a searchable PDF page.');
        pdf = core.FS.readFile('/page.pdf');
        core.FS.unlink('/page.pdf');
      } finally {
        core.destroy(renderer);
      }
    }
    const hocr =
      '<!doctype html>\n<html lang="en"><head><meta charset="utf-8"><title>OCR</title></head><body>\n' +
      api.GetHOCRText().replace('image "unknown";', 'image "dogubako-input.png";') +
      '\n</body></html>';
    return { text: api.GetUTF8Text(), tsv: tsvHeader + api.GetTSVText(), hocr, pdf };
  } finally {
    api.End();
    core.destroy(api);
    try {
      core.FS.unlink('/input');
    } catch {
      /* Initialization may have failed before staging the image. */
    }
  }
}

export async function recognizeImage(bytes: Uint8Array, psm: number, opts: OcrOptions = {}) {
  return recognize(await load(), bytes, psm, opts);
}

export async function loadOcrCommand(job: PreopenDirectory) {
  const core = await load();
  const dir = job.dir.contents;
  const read = (name: string) => {
    const node = dir.get(name);
    if (!(node instanceof WasiFile)) throw new Error('Missing OCR job input.');
    return node.data;
  };
  return () => {
    try {
      const page = recognize(core, read('ocr.input'), Number(new TextDecoder().decode(read('ocr.psm'))), {});
      dir.set('ocr.tsv', new WasiFile(encoder.encode(page.tsv)));
      dir.set('ocr.hocr', new WasiFile(encoder.encode(page.hocr)));
      return 0;
    } catch (error) {
      dir.set('ocr.error', new WasiFile(encoder.encode(String(error))));
      return 1;
    } finally {
      dir.delete('ocr.input');
    }
  };
}
