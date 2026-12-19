// @vitest-environment node
import { createQpdf } from '@mssio/qpdf-wasm';
import { existsSync, readFileSync } from 'node:fs';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { textHandlers } from './text';
import { documentsHandlers, refineDocuments } from './documents';
import { pdfPages } from './pdfRanges';
import { browserCatalog } from '../browserCatalog';

// Assemble a valid, searchable fixture with a different page width on each page
// and a text form field, so ordering, page rotation, and flattening are observable.
function fixture() {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] /NeedAppearances true /DR << /Font << /Helv 7 0 R >> >> /DA (/Helv 12 Tf 0 g) >> >>',
    '<< /Type /Pages /Count 3 /Kids [3 0 R 4 0 R 5 0 R] >>',
    ...[0, 1, 2].map(i => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ${100 + i} 200] /Resources <<>>${i === 0 ? ' /Annots [6 0 R]' : ''} >>`),
    '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /V (Dogubako) /P 3 0 R /Rect [2 2 99 40] /F 4 >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ];
  let pdf = '%PDF-1.5\n';
  const xref = ['0000000000 65535 f '];
  for (const [i, obj] of objects.entries()) {
    xref.push(String(pdf.length).padStart(10, '0') + ' 00000 n ');
    pdf += `${i + 1} 0 obj\n${obj}\nendobj\n`;
  }
  const start = pdf.length;
  pdf += `xref\n0 ${xref.length}\n${xref.join('\n')}\ntrailer\n<< /Size ${xref.length} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`;
  return new File([pdf], 'sample.pdf', { type: 'application/pdf' });
}

const input = fixture();
describe('PDF page ranges', () => {
  it('preserves Dogubako range grammar including position-based parity and duplicate pages', () => {
    expect(pdfPages('z-1:even, r1, 2,2', 4, 'pages')).toEqual([3, 1, 4, 2, 2]);
    for (const spec of ['', 'r0', '-3', '4-5', '2:even', '1:odd:', '1--3', '2,,1']) {
      expect(() => pdfPages(spec, 4, 'pages')).toThrow();
    }
  });



});

const rustAsset = 'src/lib/browser/assets/dogubako.wasm';
describe.skipIf(!existsSync(rustAsset))('native document tools in the bundled WASI engine', () => {
  beforeAll(() => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (!url.endsWith('/dogubako.wasm')) throw Error('Unexpected network request ' + url);
      return new Response(new Uint8Array(readFileSync(rustAsset)));
    }));
  });
  afterAll(() => vi.unstubAllGlobals());

  // Page tools run in the Rust engine since it replaced qpdf for them.
  function runPages(id: string, params: Record<string, unknown>, other?: File) {
    const refs = (Array.isArray(params.input) ? params.input : null) ?? ['pdf'];
    return textHandlers['pdf.' + id]({ ...params, input: ['rotate', 'merge', 'protect', 'unlock', 'repair', 'linearize', 'flatten', 'compress'].includes(id) ? refs : refs[0] },
      { file: (ref: unknown) => (ref === 'other' && other) || input });
  }
  async function qpdfRun(args: string[], options: Parameters<Awaited<ReturnType<typeof createQpdf>>['run']>[1]) {
    const qpdf = await createQpdf({ inline: true });
    try {
      return await qpdf.run(args, options);
    } finally {
      qpdf.terminate();
    }
  }
  async function pagesOf(blob: Blob) {
    const qpdf = await createQpdf({ inline: true });
    try {
      const result = await qpdf.run(['--json', '--json-key=pages', '--json-key=qpdf', 'doc.pdf'], { files: { 'doc.pdf': blob } });
      expect(result.exitCode).toBe(0);
      const data = JSON.parse(result.stdout);
      return (data.pages as { object: string }[]).map(page => data.qpdf[1]['obj:' + page.object].value);
    } finally {
      qpdf.terminate();
    }
  }

  it('converts Markdown to text and office formats in the Rust engine without loading Pandoc', async () => {
    const md = { file: () => new File(['# Hi\n\nSome *text* and $x^2$.'], 'notes.md') };
    const rst = await documentsHandlers['pdf.convert_markup']({ input: ['md'], to: 'rst', standalone: false }, md);
    expect(rst.artifacts![0].name).toBe('notes.rst');
    expect(await rst.artifacts![0].blob.text()).toBe('Hi\n==\n\nSome *text* and :math:`x^2`.\n');
    const html = await documentsHandlers['pdf.convert_markup']({ text: '# Hi', to: 'html' }, md);
    expect(html.text).toContain('<h1 id="hi">Hi</h1>');
    for (const to of ['docx', 'odt', 'epub']) {
      const out = await documentsHandlers['pdf.convert_markup']({ input: ['md'], to }, md);
      expect(out.artifacts![0].name).toBe(`notes.${to}`);
      const head = new Uint8Array(await out.artifacts![0].blob.slice(0, 2).arrayBuffer());
      expect(String.fromCharCode(...head)).toBe('PK');
    }
    // Word, OpenDocument and EPUB files read back in the Rust engine too.
    for (const ext of ['docx', 'odt', 'epub']) {
      const office = await documentsHandlers['pdf.convert_markup']({ input: ['md'], to: ext }, md);
      const file = { file: () => new File([office.artifacts![0].blob], `notes.${ext}`) };
      const back = await documentsHandlers['pdf.convert_markup']({ input: ['f'], to: 'markdown' }, file);
      expect(await back.artifacts![0].blob.text()).toMatch(/# Hi\n\nSome \*text\* and \$x\^(\{2\}|2)\$\.\n$/);
    }
    // The fetch stub throws for anything but the Rust engine, so Pandoc was never loaded.
  });

  it('compresses losslessly in the Rust engine without qpdf', async () => {
    const out = await runPages('compress', { preset: 'lossless' });
    expect(out.artifacts![0].blob.size).toBeLessThanOrEqual(input.size);
    expect(await pagesOf(out.artifacts![0].blob)).toHaveLength(3);
    expect(refineDocuments(browserCatalog(['pdf.compress'])[0]).params.find(p => p.name === 'preset')?.default).toBe('lossless');
    await expect(runPages('compress', { preset: 'screen' })).rejects.toThrow(/losslessly/);
  });

  it('extracts, reorders and deletes the requested pages', async () => {
    const extracted = await runPages('extract_pages', { pages: '2-z' });
    expect((await pagesOf(extracted.artifacts![0].blob)).map(p => p['/MediaBox'][2])).toEqual([101, 102]);
    const reversed = await runPages('reorder', { order: '2,1,2', reverse: true });
    expect((await pagesOf(reversed.artifacts![0].blob)).map(p => p['/MediaBox'][2])).toEqual([101, 100, 101]);
    const deleted = await runPages('delete_pages', { pages: '1,1,3' });
    expect(deleted.data).toEqual({ deleted: 2, remaining: 1 });
    await expect(runPages('delete_pages', { pages: '1-z' })).rejects.toThrow(/delete every page/);
  });

  it('merges selected pages and splits at intervals and at selected ranges', async () => {
    const merged = await runPages('merge', { input: ['a', 'b'], ranges: '\n3-2', output_name: 'joined' });
    expect(merged.artifacts![0].name).toBe('joined.pdf');
    expect((await pagesOf(merged.artifacts![0].blob)).map(p => p['/MediaBox'][2])).toEqual([100, 101, 102, 102, 101]);
    const split = await runPages('split', { mode: 'every', every: 2 });
    expect(split.artifacts?.map(a => a.name)).toEqual(['sample-p1-2.pdf', 'sample-p3-3.pdf']);
    const custom = await runPages('split', { mode: 'ranges', ranges: '3-1:odd;2' });
    expect(custom.data).toEqual({ pages: 3, parts: 2 });
    expect(await pagesOf(custom.artifacts![0].blob)).toHaveLength(2);
    await expect(runPages('merge', { input: ['a'] })).rejects.toThrow(/at least two/);
  });

  it('rotates selected pages with relative and absolute rotation', async () => {
    const rotated = await runPages('rotate', { pages: '2', angle: '270' });
    expect((await pagesOf(rotated.artifacts![0].blob)).map(p => p['/Rotate'] ?? 0)).toEqual([0, 270, 0]);
    const file = new File([rotated.artifacts![0].blob], 'rotated.pdf');
    const absolute = await runPages('rotate', { input: ['other'], pages: '2', angle: '90', absolute: true }, file);
    expect((await pagesOf(absolute.artifacts![0].blob))[1]['/Rotate']).toEqual(90);
  });

  it('round-trips a password-protected PDF including owner and user permissions', async () => {
    const output = await runPages('protect', { input: ['pdf'], owner_password: 'owner', user_password: 'reader', allow: ['copy'] });
    const file = new File([output.artifacts![0].blob], 'protected.pdf');
    const report = await qpdfRun(['--password=reader', '--json', '--json-key=encrypt', 'protected.pdf'], { files: { 'protected.pdf': file } });
    const { encrypt } = JSON.parse(report.stdout);
    expect(encrypt.encrypted).toBe(true);
    expect(encrypt.parameters.bits).toBe(256);
    expect(encrypt.capabilities.extract).toBe(true);
    expect(encrypt.capabilities.printlow).toBe(false);
    await expect(runPages('unlock', { input: ['other'], password: 'wrong' }, file)).rejects.toThrow(/incorrect/);
    const unlocked = await runPages('unlock', { input: ['other'], password: 'reader' }, file);
    expect(await pagesOf(unlocked.artifacts![0].blob)).toHaveLength(3);
  });
  it('repairs a PDF whose cross-reference offsets are wrong', async () => {
    const bytes = new Uint8Array(await input.arrayBuffer());
    const broken = new File([bytes.subarray(0, 9), new TextEncoder().encode('%' + 'x'.repeat(200) + '\n'), bytes.subarray(9)], 'broken.pdf');
    const fixed = await runPages('repair', { input: ['other'] }, broken);
    expect(await pagesOf(fixed.artifacts![0].blob)).toHaveLength(3);
    expect(fixed.warnings?.join(' ')).toMatch(/cross-reference/);
  });
  it('extracts embedded images without Poppler', async () => {
    // A 2x1 RGB image (red, blue) with a soft mask, drawn once.
    const content = 'q 100 0 0 50 0 0 cm /Im0 Do Q';
    const objects = [
      '<< /Type /Catalog /Pages 2 0 R >>',
      '<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>',
      `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
      '<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 6 0 R /Length 6 >>\nstream\n\xff\x00\x00\x00\x00\xff\nendstream',
      '<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 /Length 2 >>\nstream\n\xff\x80\nendstream',
    ];
    let pdf = '%PDF-1.5\n';
    const xref = ['0000000000 65535 f '];
    for (const [i, obj] of objects.entries()) {
      xref.push(String(pdf.length).padStart(10, '0') + ' 00000 n ');
      pdf += `${i + 1} 0 obj\n${obj}\nendobj\n`;
    }
    const start = pdf.length;
    pdf += `xref\n0 ${xref.length}\n${xref.join('\n')}\ntrailer\n<< /Size ${xref.length} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`;
    const bytes = Uint8Array.from(pdf, c => c.charCodeAt(0));
    const file = new File([bytes], 'pictures.pdf', { type: 'application/pdf' });
    const reply = await textHandlers['pdf.extract_images']({ input: 'pdf' }, { file: () => file });
    expect(reply.artifacts).toHaveLength(1);
    expect(reply.artifacts![0].name).toBe('pictures-001-000.png');
    const png = new Uint8Array(await reply.artifacts![0].blob.arrayBuffer());
    expect(png[25]).toBe(6); // PNG colour type 6: RGB with alpha
  });

  it('extracts text without Poppler', async () => {
    const content = 'BT /F1 12 Tf 50 700 Td (Hello from Dogubako) Tj ET';
    const objects = [
      '<< /Type /Catalog /Pages 2 0 R >>',
      '<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
      '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
      '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
      `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    ];
    let pdf = '%PDF-1.4\n';
    const xref = ['0000000000 65535 f '];
    for (const [i, obj] of objects.entries()) {
      xref.push(String(pdf.length).padStart(10, '0') + ' 00000 n ');
      pdf += `${i + 1} 0 obj\n${obj}\nendobj\n`;
    }
    const start = pdf.length;
    pdf += `xref\n0 ${xref.length}\n${xref.join('\n')}\ntrailer\n<< /Size ${xref.length} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`;
    const file = new File([pdf], 'hello.pdf', { type: 'application/pdf' });
    const reply = await textHandlers['pdf.extract_text']({ input: ['pdf'] }, { file: () => file });
    expect(reply.text).toContain('Hello from Dogubako');
    const doc = await textHandlers['text.extract']({ file: 'pdf' }, { file: () => file });
    expect(doc.text).toContain('Hello from Dogubako');
  });

  it('inspects a PDF without Poppler or qpdf', async () => {
    const reply = await runPages('info', {});
    const data = reply.data as { pages: number; forms: string; encryption: string[]; table: { rows: string[][] } };
    expect(data.pages).toBe(3);
    expect(data.forms).toBe('AcroForm');
    expect(data.encryption).toEqual(['File is not encrypted']);
  });

  it('flattens form fields into the page', async () => {
    const flat = await runPages('flatten', { input: ['other'], which: 'all' }, input);
    expect((await pagesOf(flat.artifacts![0].blob))[0]['/Annots']).toBeUndefined();
  });
  it('produces linearized files that qpdf checks clean', async () => {
    const web = await runPages('linearize', { input: ['other'] }, input);
    const blob = web.artifacts![0].blob;
    expect(await blob.slice(0, 512).text()).toContain('/Linearized');
    expect(await pagesOf(blob)).toHaveLength(3);
    const check = await qpdfRun(['--check-linearization', 'doc.pdf'], { files: { 'doc.pdf': blob } });
    expect(check.exitCode).toBe(0);
    expect(check.stdout).toContain('no linearization errors');
  });
  it('edits and completely removes metadata', async () => {
    const edited = await textHandlers['pdf.metadata_edit']({ input: ['pdf'], author: 'Café', title: 'Local' }, { file: () => input });
    expect(edited.data).toMatchObject({ metadata: { Author: 'Café', Title: 'Local' } });
    const file = new File([edited.artifacts![0].blob], 'tagged.pdf');
    const clean = await textHandlers['pdf.metadata_edit']({ input: ['pdf'], clear_all: true }, { file: () => file });
    expect(clean.data).toEqual({ metadata: {} });
  });
  it('fills and inspects a real AcroForm, generating appearances and flattening', async () => {
    const run = (tool: string, file: File, params = {}) => textHandlers[tool]({ input: 'pdf', ...params }, { file: () => file });
    expect((await run('pdf.form_fields', input)).data).toMatchObject({ fill_template: { Name: 'Dogubako' } });
    const filled = await run('pdf.form_fill', input, { values: { Name: 'Hello' } });
    const named = new File([filled.artifacts![0].blob], 'filled.pdf');
    expect((await run('pdf.form_fields', named)).data).toMatchObject({ fill_template: { Name: 'Hello' } });
    const flattened = await run('pdf.form_fill', input, { values: { Name: 'Hello' }, flatten: true });
    expect(flattened.data).toMatchObject({ flattened: true });
    expect((await run('pdf.form_fields', new File([flattened.artifacts![0].blob], 'flat.pdf'))).data).toMatchObject({ count: 0 });
  });
  it('creates a PDF from a PNG and applies page numbers and a watermark', async () => {
    const png = new File([Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAUAAAAFCAIAAAACDbGyAAAAFElEQVR4nGP8//8/AxJgYkAFpPIB6vYDBxf2tWQAAAAASUVORK5CYII=', 'base64')], 'image.png');
    const fromImage = await textHandlers['pdf.from_images']({ input: ['image'] }, { file: () => png });
    expect(fromImage.data).toMatchObject({ pages: 1 });
    const doc = new File([fromImage.artifacts![0].blob], 'photo.pdf');
    const numbered = await textHandlers['pdf.page_numbers']({ input: ['pdf'], format: 'Page {n} of {total}' }, { file: () => doc });
    const stamped = await textHandlers['pdf.watermark']({ input: ['pdf'], text: 'DRAFT' }, {
      file: () => new File([numbered.artifacts![0].blob], 'numbered.pdf'),
    });
    expect(stamped.artifacts![0].name).toBe('numbered-watermarked.pdf');
    const qpdf = await createQpdf({ inline: true });
    expect((await qpdf.info(stamped.artifacts![0].blob)).pageCount).toBe(1);
    qpdf.terminate();
  });
});
