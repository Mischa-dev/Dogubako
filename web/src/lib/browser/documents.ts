import type { PdfInput, Qpdf } from '@mssio/qpdf-wasm';
import { formatBytes } from '../format';
import type { ToolInfo } from '../types';
import { pdfPages, qpdfRange } from './pdfRanges';
import { invalid, type BrowserArtifact, type BrowserHandler, type BrowserHandlers, type BrowserResult } from './types';

type Params = Record<string, unknown>;
type Inputs = Record<string, PdfInput>;
const INPUT = 'input.pdf';
const OUTPUT = 'output.pdf';

function pdfName(file: File, suffix: string): string {
  return file.name.replace(/(?!^)\.[^.]*$/, '') + '-' + suffix + '.pdf';
}

function artifact(name: string, bytes: Uint8Array<ArrayBuffer> | File, label?: string): BrowserArtifact {
  return { name, blob: new Blob([bytes], { type: 'application/pdf' }), label };
}

/** One worker and in-memory filesystem per job; only generated names reach qpdf. */
class PdfRun {
  warnings: string[] = [];
  constructor(private qpdf: Qpdf) {}

  async command(args: string[], files: Inputs, param = 'input') {
    const out = await this.qpdf.run(args, { files });
    if (out.exitCode !== 0 && out.exitCode !== 3) {
      if (/invalid password/i.test(out.stderr)) {
        invalid(param, param === 'password' ? 'The password is incorrect' : 'This PDF requires a password to open');
      }
      invalid(param, out.stderr.trim().slice(0, 2000) || 'Could not read the PDF');
    }
    this.warnings.push(...out.stderr.split('\n').filter(line => line.startsWith('WARNING:')).slice(0, 20));
    return out;
  }

  async write(args: string[], files: Inputs, param?: string) {
    const { files: outputs } = await this.command(args, files, param);
    if (!outputs[OUTPUT]?.length) throw new Error('qpdf did not produce a PDF');
    return outputs[OUTPUT];
  }

  async count(file: File): Promise<number> {
    const out = await this.command(['--show-npages', INPUT], { [INPUT]: file });
    const n = Number(out.stdout.trim());
    if (!Number.isSafeInteger(n) || n < 1) invalid('input', 'The PDF has no readable pages');
    return n;
  }

  select(file: File, pages: number[]) {
    return this.write([INPUT, '--pages', '.', qpdfRange(pages), '--', OUTPUT], { [INPUT]: file });
  }
}

type Operation = (run: PdfRun, files: File[], params: Params) => Promise<BrowserResult>;

function handler(operate: Operation): BrowserHandler {
  return async (params, ctx) => {
    const refs = Array.isArray(params.input) ? params.input : [params.input];
    if (!refs.length || refs[0] == null) invalid('input', 'Choose a PDF');
    const files = refs.map(ref => ctx.file(ref));
    const { createQpdf } = await import('@mssio/qpdf-wasm');
    const qpdf = await createQpdf({ inline: true });
    try {
      const run = new PdfRun(qpdf);
      const result = await operate(run, files, params);
      return { ...result, warnings: run.warnings };
    } finally {
      qpdf.terminate();
    }
  };
}

async function merge(run: PdfRun, files: File[], p: Params): Promise<BrowserResult> {
  if (files.length < 2) invalid('input', 'Select at least two PDFs to merge');
  const lines = String(p.ranges ?? '').replace(/\r?\n$/, '').split(/\r?\n/);
  if (lines.length > files.length) invalid('ranges', 'More range lines than input files');
  const inputs: Inputs = {};
  const args = ['--empty', '--pages'];
  let total = 0;
  for (const [i, file] of files.entries()) {
    const name = `input-${i}.pdf`;
    inputs[name] = file;
    const count = await run.count(file);
    const range = lines[i]?.trim();
    const pages = range ? pdfPages(range, count, 'ranges') : undefined;
    args.push(name, pages ? qpdfRange(pages) : '1-z');
    total += pages?.length ?? count;
  }
  const bytes = await run.write([...args, '--', OUTPUT], inputs);
  const name = String(p.output_name || 'merged.pdf').split(/[\\/]/).pop() || 'merged.pdf';
  return { artifacts: [artifact(/\.pdf$/i.test(name) ? name : name + '.pdf', bytes)], data: { files: files.length, pages: total } };
}

async function split(run: PdfRun, [file]: File[], p: Params): Promise<BrowserResult> {
  const n = await run.count(file);
  const artifacts: BrowserArtifact[] = [];
  if (p.mode === 'ranges') {
    const ranges = String(p.ranges ?? '').split(/[;\n]/).map(group => group.trim()).filter(Boolean);
    if (!ranges.length) invalid('ranges', 'No ranges given');
    for (const [i, range] of ranges.entries()) {
      const pages = pdfPages(range, n, 'ranges');
      const label = pages.length === 1 ? 'p' + pages[0] : `p${pages[0]}-${pages[pages.length - 1]}`;
      artifacts.push(artifact(pdfName(file, label), await run.select(file, pages), `part ${i + 1}`));
    }
  } else {
    const every = p.mode === 'single' ? 1 : Number(p.every ?? 1);
    if (!Number.isSafeInteger(every) || every < 1) invalid('every', 'Choose a positive number of pages per file');
    if (every >= n) invalid('every', `The document has only ${n} page(s); nothing to split`);
    const { files } = await run.command([INPUT, '--split-pages=' + every, 'part-%d.pdf'], { [INPUT]: file });
    for (const [name, bytes] of Object.entries(files).sort(([a], [b]) => a.localeCompare(b, 'en', { numeric: true }))) {
      const range = name.slice(5, -4).split('-').map(Number).join('-');
      artifacts.push(artifact(pdfName(file, 'p' + range), bytes, `part ${artifacts.length + 1}`));
    }
  }
  return { artifacts, data: { pages: n, parts: artifacts.length } };
}

async function extract(run: PdfRun, [file]: File[], p: Params): Promise<BrowserResult> {
  const count = await run.count(file);
  const pages = pdfPages(String(p.pages ?? ''), count, 'pages');
  return { artifacts: [artifact(pdfName(file, 'extract'), await run.select(file, pages))], data: { pages: pages.length, source_pages: count } };
}

async function reorder(run: PdfRun, [file]: File[], p: Params): Promise<BrowserResult> {
  const count = await run.count(file);
  if (!p.order && !p.reverse) invalid('order', 'Give a new page order or enable reverse');
  const pages = pdfPages(String(p.order || '1-z'), count, 'order');
  if (p.reverse) pages.reverse();
  return { artifacts: [artifact(pdfName(file, 'reordered'), await run.select(file, pages))], data: { order: qpdfRange(pages), pages: pages.length } };
}

async function deletePages(run: PdfRun, [file]: File[], p: Params): Promise<BrowserResult> {
  const count = await run.count(file);
  const remove = new Set(pdfPages(String(p.pages ?? ''), count, 'pages'));
  const keep = Array.from({ length: count }, (_, i) => i + 1).filter(page => !remove.has(page));
  if (!keep.length) invalid('pages', 'This would delete every page');
  return { artifacts: [artifact(pdfName(file, 'trimmed'), await run.select(file, keep))], data: { deleted: remove.size, remaining: keep.length } };
}

async function rotate(run: PdfRun, files: File[], p: Params): Promise<BrowserResult> {
  const angle = String(p.angle ?? '90');
  if (!['90', '180', '270'].includes(angle)) invalid('angle', 'Choose 90, 180 or 270 degrees');
  const artifacts = [];
  for (const file of files) {
    const range = p.pages ? qpdfRange(pdfPages(String(p.pages), await run.count(file), 'pages')) : '1-z';
    const bytes = await run.write([INPUT, `--rotate=${p.absolute ? '' : '+'}${angle}:${range}`, OUTPUT], { [INPUT]: file });
    artifacts.push(artifact(pdfName(file, 'rotated'), bytes));
  }
  return { artifacts };
}

function batch(suffix: string, options: (p: Params) => string[]): BrowserHandler {
  return handler(async (run, files, p) => {
    const artifacts = [];
    const report = [];
    for (const file of files) {
      const previous = run.warnings.length;
      const bytes = await run.write([...options(p), INPUT, OUTPUT], { [INPUT]: file });
      artifacts.push(artifact(pdfName(file, suffix), bytes));
      report.push({ file: file.name, warnings: run.warnings.length - previous, input_size: file.size, output_size: bytes.byteLength });
    }
    return { artifacts, data: { files: report } };
  });
}

function password(p: Params, field: string, required: boolean): string {
  const value = String(p[field] ?? '');
  if (required && !value) invalid(field, 'Enter a password');
  if (/[\r\n\0]/.test(value)) invalid(field, 'Passwords cannot contain line breaks or NUL');
  return value;
}

function crypt(protect: boolean): BrowserHandler {
  return handler(async (run, files, p) => {
    const job: Record<string, unknown> = { inputFile: INPUT, outputFile: OUTPUT };
    let data;
    if (protect) {
      const owner = password(p, 'owner_password', true);
      const user = password(p, 'user_password', false);
      if (owner === user) invalid('owner_password', 'Must differ from the open password');
      const allow = Array.isArray(p.allow) ? p.allow.map(String) : ['print', 'copy'];
      const yn = (action: string) => allow.includes(action) ? 'y' : 'n';
      job.encrypt = { userPassword: user, ownerPassword: owner, '256bit': {
        print: allow.includes('print') ? 'full' : 'none', modifyOther: yn('modify'), extract: yn('copy'),
        annotate: yn('annotate'), form: yn('forms'), assemble: yn('assemble'),
      } };
      data = { encryption: 'AES-256', open_password: !!user, allowed: allow };
    } else {
      job.password = password(p, 'password', true);
      job.decrypt = '';
    }
    const artifacts = [];
    for (const file of files) {
      const bytes = await run.write(['--job-json-file=job.json'], {
        [INPUT]: file, 'job.json': new TextEncoder().encode(JSON.stringify(job)),
      }, protect ? 'input' : 'password');
      artifacts.push(artifact(pdfName(file, protect ? 'protected' : 'unlocked'), bytes));
    }
    return { artifacts, data };
  });
}

const compress: Operation = async (run, files, p) => {
  if ((p.preset ?? 'lossless') !== 'lossless' || p.grayscale) {
    invalid('preset', 'Browser compression supports the lossless preset in the original colors');
  }
  const rows = [];
  const artifacts = [];
  for (const file of files) {
    const args = ['--object-streams=generate', '--compress-streams=y', '--recompress-flate', '--compression-level=9', '--remove-unreferenced-resources=yes'];
    if (p.linearize) args.push('--linearize');
    const bytes = await run.write([...args, INPUT, OUTPUT], { [INPUT]: file });
    const smaller = bytes.byteLength < file.size;
    const chosen = smaller ? bytes : file;
    if (!smaller) run.warnings.push(`${file.name}: already well compressed; the original is returned unchanged`);
    const output = artifact(pdfName(file, 'compressed'), chosen);
    artifacts.push(output);
    const saved = ((file.size - output.blob.size) * 100 / Math.max(1, file.size)).toFixed(1) + '%';
    rows.push([file.name, formatBytes(file.size), formatBytes(output.blob.size), saved, smaller ? 'qpdf' : 'original']);
  }
  return { artifacts, data: { table: { columns: ['File', 'Before', 'After', 'Saved', 'Method'], rows } } };
};

/** Finish the Rust form filler with the same appearance generation used on desktop. */
export async function finishBrowserPdfForm(filled: BrowserResult, flatten: boolean): Promise<BrowserResult> {
  const form = filled.artifacts?.[0];
  if (!form) throw new Error('The form filler returned no PDF');
  const { createQpdf } = await import('@mssio/qpdf-wasm');
  const qpdf = await createQpdf({ inline: true });
  try {
    const run = new PdfRun(qpdf);
    const args = ['--generate-appearances'];
    if (flatten) args.push('--flatten-annotations=all');
    const bytes = await run.write([...args, INPUT, OUTPUT], { [INPUT]: form.blob });
    return {
      ...filled, data: { ...filled.data as object, flattened: flatten },
      artifacts: [artifact(form.name, bytes)], warnings: [...(filled.warnings ?? []), ...run.warnings],
    };
  } finally {
    qpdf.terminate();
  }
}

const ocr: Operation = async (run, files, params) => {
  if (String(params.languages ?? 'eng').trim() !== 'eng') invalid('languages', 'The browser edition includes English (eng)');
  const dpi = Number(params.dpi ?? 300);
  if (!Number.isInteger(dpi) || dpi < 100 || dpi > 600) invalid('dpi', 'Choose a resolution from 100 to 600 DPI');
  const textOnly = params.output === 'text';
  if (!textOnly && params.output && params.output !== 'pdf') invalid('output', 'Choose text or searchable PDF');
  const format = textOnly ? 'png' : String(params.image_format ?? 'jpeg');
  if (!['jpeg', 'png'].includes(format)) invalid('image_format', 'Choose JPEG or PNG');
  const { textHandlers } = await import('./text');
  const { recognizeImage } = await import('./ocr');
  const artifacts: BrowserArtifact[] = [];
  const texts: string[] = [];
  let total = 0;
  for (const file of files) {
    const count = await run.count(file);
    const selected = Array.from(new Set(pdfPages(String(params.pages || '1-z'), count, 'pages'))).sort((a, b) => a - b);
    const text: string[] = [];
    const pages: Inputs = {};
    const mergeArgs = ['--empty', '--pages'];
    // Bound raster memory. Keep only the current page image and the finished OCR outputs.
    for (const page of selected) {
      const rendered = await textHandlers['pdf.to_images']({
        input: ['source'], pages: String(page), dpi, format, quality: 85,
      }, { file: () => file });
      const image = rendered.artifacts?.[0];
      if (!image) throw new Error(`Could not render page ${page}`);
      const result = await recognizeImage(new Uint8Array(await image.blob.arrayBuffer()), 3, { dpi, pdf: !textOnly });
      if (textOnly) {
        text.push(result.text + '\f');
      } else {
        if (!result.pdf?.length) throw new Error(`OCR produced no searchable PDF for page ${page}`);
        const name = `page-${page}.pdf`;
        pages[name] = result.pdf;
        mergeArgs.push(name, '1-z');
      }
    }
    total += selected.length;
    if (textOnly) {
      const pageText = text.join('');
      texts.push((files.length > 1 ? `===== ${file.name} =====\n` : '') + pageText);
      artifacts.push({ name: pdfName(file, 'ocr').replace(/\.pdf$/, '.txt'), blob: new Blob([pageText], { type: 'text/plain' }) });
    } else {
      const combined = await run.write([...mergeArgs, '--', OUTPUT], pages);
      artifacts.push(artifact(pdfName(file, 'ocr'), combined));
    }
  }
  return { artifacts, data: { pages: total, languages: 'eng' },
    ...(textOnly ? { text: texts.join(''), text_mime: 'text/plain' } : {}) };
};

export function refineDocuments(tool: ToolInfo): ToolInfo {
  if (tool.id === 'pdf.ocr') return { ...tool, params: tool.params.map(p => p.name === 'languages'
    ? { ...p, type: 'enum', multi: false, options: [{ value: 'eng', label: 'English' }], default: 'eng',
        description: 'English recognition is included in this browser edition.' } : p) };
  if (tool.id !== 'pdf.compress') return tool;
  return { ...tool, description: 'Shrink PDFs losslessly by packing objects into compressed streams. Keeps the smallest result.',
    params: tool.params.filter(p => p.name !== 'grayscale').map(p => p.name === 'preset' && p.type === 'enum'
      ? { ...p, default: 'lossless', options: p.options.filter(o => o.value === 'lossless') } : p),
  };
}

export const documentsHandlers: BrowserHandlers = {
  'pdf.convert_markup': async (p, ctx) => (await import('./pandoc')).convertMarkup(p, ctx),
  'pdf.merge': handler(merge), 'pdf.split': handler(split), 'pdf.extract_pages': handler(extract),
  'pdf.reorder': handler(reorder), 'pdf.delete_pages': handler(deletePages), 'pdf.rotate': handler(rotate),
  'pdf.flatten': batch('flattened', p => {
    const which = String(p.which ?? 'all');
    if (!['all', 'print', 'screen'].includes(which)) invalid('which', 'Choose an annotation mode');
    return ['--generate-appearances', '--flatten-annotations=' + which];
  }),
  'pdf.repair': batch('repaired', () => ['--object-streams=preserve']),
  'pdf.linearize': batch('web', () => ['--linearize']),
  'pdf.ocr': handler(ocr), 'pdf.protect': crypt(true), 'pdf.unlock': crypt(false), 'pdf.compress': handler(compress),
};
