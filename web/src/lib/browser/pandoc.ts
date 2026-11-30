/// <reference types="vite/client" />
// The upstream browser entry uses a bare dynamic .wasm import. Load the
// package's engine factory with a Vite asset URL so it works on static hosts.
import { createPandocInstance } from '../../../node_modules/pandoc-wasm/src/core.js';
import wasmUrl from '../../../node_modules/pandoc-wasm/src/pandoc.wasm?url';
import { invalid, type BrowserHandler, type BrowserResult } from './types';

const readers: Record<string, string[]> = {
  markdown: ['md', 'markdown', 'mkd', 'txt'], gfm: [], commonmark: [], html: ['html', 'htm', 'xhtml'],
  docx: ['docx'], odt: ['odt'], epub: ['epub'], rst: ['rst'], latex: ['tex', 'latex'], org: ['org'],
  textile: ['textile'], mediawiki: ['wiki', 'mediawiki'], docbook: ['dbk', 'docbook'], rtf: ['rtf'],
  ipynb: ['ipynb'], csv: ['csv'],
};
const writers: Record<string, [string, string]> = {
  html: ['html', 'text/html'], docx: ['docx', 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'],
  odt: ['odt', 'application/vnd.oasis.opendocument.text'], epub: ['epub', 'application/epub+zip'],
  markdown: ['md', 'text/markdown'], gfm: ['md', 'text/markdown'], rst: ['rst', 'text/plain'], latex: ['tex', 'application/x-tex'],
  org: ['org', 'text/plain'], asciidoc: ['adoc', 'text/plain'], mediawiki: ['wiki', 'text/plain'], textile: ['textile', 'text/plain'],
  rtf: ['rtf', 'application/rtf'], docbook: ['xml', 'application/xml'], plain: ['txt', 'text/plain'], typst: ['typ', 'text/plain'],
};
const externalMetadata = new Set([
  'cover-image', 'epub-cover-image', 'css', 'stylesheet', 'epub-fonts', 'include-before', 'include-after',
  'bibliography', 'csl', 'reference-doc', 'template', 'epub-embed-font',
]);

/** Match the native two-pass writer: keep embedded data and replace external images with their alt text. */
function sanitizedAst(source: string, title: string): string {
  const ast = JSON.parse(source, (key, value) => {
    if (value?.t === 'Image' && !String(value.c[2][0]).startsWith('data:')) {
      return { t: 'Span', c: [value.c[0], value.c[1]] };
    }
    if (key === 'meta' && value && typeof value === 'object') {
      for (const name of externalMetadata) delete value[name];
    }
    return value;
  });
  if (title && !ast.meta.title) ast.meta.title = { t: 'MetaString', c: title };
  return JSON.stringify(ast);
}

export const convertMarkup: BrowserHandler = async (p, ctx) => {
  const to = String(p.to ?? 'html');
  if (!Object.hasOwn(writers, to)) invalid('to', 'Choose a supported output format');
  const [extension, mime] = writers[to];
  const from = String(p.from ?? 'auto');
  if (from !== 'auto' && !Object.hasOwn(readers, from)) invalid('from', 'Choose a supported input format');
  const documents: { name: string; reader: string; file: Blob }[] = [];
  if (typeof p.text === 'string' && p.text.trim()) {
    documents.push({ name: 'document', reader: from === 'auto' ? 'markdown' : from, file: new Blob([p.text]) });
  }
  for (const ref of Array.isArray(p.input) ? p.input : p.input ? [p.input] : []) {
    const file = ctx.file(ref);
    const ext = file.name.split('.').pop()?.toLowerCase() ?? '';
    const reader = from === 'auto' ? Object.keys(readers).find(id => readers[id].includes(ext)) : from;
    if (!reader) invalid('from', `Cannot detect the format of ${file.name}. Choose the input format.`);
    documents.push({ name: file.name, reader, file });
  }
  if (!documents.length) invalid('input', 'Provide input files or paste text');
  const response = await fetch(wasmUrl);
  if (!response.ok) throw new Error(`Could not load the bundled Pandoc engine (HTTP ${response.status})`);
  const engine = await createPandocInstance(await response.arrayBuffer());
  const binary = ['docx', 'odt', 'epub'].includes(to);
  const artifacts = [];
  const warnings: string[] = [];
  const result: BrowserResult = { warnings };
  const usedNames = new Set<string>();
  for (const { name, reader, file } of documents) {
    const stem = name.replace(/(?!^)\.[^.]*$/, '');
    const options = { from: reader, to, sandbox: true, standalone: p.standalone !== false, 'input-files': ['source'], 'output-file': 'output' };
    let input: Blob = file;
    if (binary) {
      const parsed = await engine.convert({ from: reader, to: 'json', sandbox: true, 'input-files': ['source'] }, null, { source: input });
      if (parsed.stderr.trim()) invalid('input', `${name}: ${parsed.stderr.trim()}`);
      input = new Blob([sanitizedAst(parsed.stdout, to === 'epub' ? stem : '')]);
      warnings.push(...parsed.warnings.filter(w => w.verbosity === 'WARNING').map(w => w.pretty));
      options.from = 'json';
    }
    const converted = await engine.convert(options, null, { source: input });
    if (converted.stderr.trim()) invalid('input', `${name}: ${converted.stderr.trim()}`);
    warnings.push(...converted.warnings.filter(w => w.verbosity === 'WARNING').map(w => w.pretty));
    const blob = new Blob([converted.files.output ?? ''], { type: mime });
    if (binary && !blob.size) throw new Error('Pandoc did not produce a document');
    let output = stem + '.' + extension;
    for (let i = 2; usedNames.has(output.toLowerCase()); i++) output = `${stem}-${i}.${extension}`;
    usedNames.add(output.toLowerCase());
    artifacts.push({ name: output, blob });
    if (documents.length === 1 && !binary && blob.size < 2 * 1024 * 1024) {
      result.text = await blob.text();
      result.text_mime = to === 'html' || to === 'markdown' || to === 'gfm' ? mime : 'text/plain';
    }
  }
  return { ...result, artifacts };
};
