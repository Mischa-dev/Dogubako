import type { ToolInfo } from '../types';
import { pdfPages } from './pdfRanges';
import { invalid, type BrowserArtifact, type BrowserHandler, type BrowserHandlers } from './types';


function pdfName(file: File, suffix: string): string {
  return file.name.replace(/(?!^)\.[^.]*$/, '') + '-' + suffix + '.pdf';
}

/** Page count from the Rust engine's PDF inspector. */
async function pageCount(file: File): Promise<number> {
  const { textHandlers } = await import('./text');
  const info = await textHandlers['pdf.info']({ input: ['doc'] }, { file: () => file });
  const n = Number((info.data as { pages?: number } | undefined)?.pages);
  if (!Number.isSafeInteger(n) || n < 1) invalid('input', 'The PDF has no readable pages');
  return n;
}

const ocr: BrowserHandler = async (params, ctx) => {
  const refs = Array.isArray(params.input) ? params.input : [params.input];
  if (!refs.length || refs[0] == null) invalid('input', 'Choose a PDF');
  const files = refs.map(ref => ctx.file(ref));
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
    const count = await pageCount(file);
    const selected = Array.from(new Set(pdfPages(String(params.pages || '1-z'), count, 'pages'))).sort((a, b) => a - b);
    const text: string[] = [];
    const pages: File[] = [];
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
        pages.push(new File([new Uint8Array(result.pdf)], `page-${page}.pdf`, { type: 'application/pdf' }));
      }
    }
    total += selected.length;
    if (textOnly) {
      const pageText = text.join('');
      texts.push((files.length > 1 ? `===== ${file.name} =====\n` : '') + pageText);
      artifacts.push({ name: pdfName(file, 'ocr').replace(/\.pdf$/, '.txt'), blob: new Blob([pageText], { type: 'text/plain' }) });
    } else {
      // The Rust engine joins the per-page PDFs that Tesseract wrote.
      const combined = pages.length === 1 ? pages[0] : (await textHandlers['pdf.merge'](
        { input: pages.map((_, i) => String(i)) }, { file: ref => pages[Number(ref)] })).artifacts?.[0]?.blob;
      if (!combined) throw new Error('Could not assemble the searchable PDF');
      artifacts.push({ name: pdfName(file, 'ocr'), blob: new Blob([combined], { type: 'application/pdf' }) });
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
  // Our own converter handles Markdown, HTML, CSV and notebooks into every text
  // format; Pandoc (loaded only then) covers DOCX, ODT, EPUB and the other readers.
  'pdf.convert_markup': async (p, ctx) => {
    const { textHandlers } = await import('./text');
    try {
      return await textHandlers['pdf.convert_markup'](p, ctx);
    } catch (e) {
      if ((e as { code?: string }).code !== 'unsupported') throw e;
    }
    return (await import('./pandoc')).convertMarkup(p, ctx);
  },
  'pdf.ocr': ocr,
};
