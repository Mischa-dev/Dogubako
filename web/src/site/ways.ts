/** One description per tool. The command, the HTTP call and the MCP call are all written from it. */
export type Param =
  | { k: string; label: string; kind: 'files' | 'list'; v: string[] }
  | { k: string; label: string; kind: 'number'; v: number }
  | { k: string; label: string; kind: 'choice'; v: string; show: string }
  | { k: string; label: string; kind: 'text'; v: string }
  | { k: string; label: string; kind: 'bool'; v: boolean };
export interface Way { name: string; out?: string; params: Param[] }

export const WAYS: Record<string, Way> = {
  'image.compress': { name: 'Compress images', params: [
    { k: 'input', label: 'Images', kind: 'files', v: ['photo.jpg'] },
    { k: 'quality', label: 'Quality', kind: 'number', v: 75 },
    { k: 'format', label: 'Output format', kind: 'choice', v: 'webp', show: 'WebP' },
  ] },
  'video.compress': { name: 'Compress video', params: [
    { k: 'input', label: 'Video', kind: 'files', v: ['talk.mov'] },
    { k: 'mode', label: 'Mode', kind: 'choice', v: 'size', show: 'To a target file size' },
    { k: 'target_mb', label: 'Target size (MB)', kind: 'number', v: 25 },
  ] },
  'speech.transcribe': { name: 'Transcribe', params: [
    { k: 'input', label: 'Audio or video', kind: 'files', v: ['interview.m4a'] },
    { k: 'formats', label: 'Formats', kind: 'list', v: ['srt', 'txt'] },
  ] },
  'pdf.merge': { name: 'Merge PDFs', out: 'merged.pdf', params: [
    { k: 'input', label: 'PDF files, in order', kind: 'files', v: ['cover.pdf', 'lease.pdf'] },
  ] },
  'dev.json': { name: 'Format JSON', params: [
    { k: 'text', label: 'JSON', kind: 'text', v: '{"b":1,"a":[1,2]}' },
    { k: 'sort_keys', label: 'Sort object keys', kind: 'bool', v: true },
  ] },
  'files.hash': { name: 'File hash', params: [
    { k: 'input', label: 'Files', kind: 'files', v: ['ubuntu.iso'] },
    { k: 'algorithms', label: 'Algorithms', kind: 'list', v: ['sha256', 'blake3'] },
  ] },
};

const quote = (s: string) => (/^[\w@%+=:,./-]+$/.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`);
const dashes = (s: string) => s.replace(/_/g, '-');
const args = (t: Way) => Object.fromEntries(t.params.map((p) => [p.k, p.kind === 'files' ? p.v.map((_, i) => `f_${i + 1}`) : p.v]));

export function cli(id: string, t: Way) {
  const [category, name] = id.split('.');
  const parts = ['dogubako', category, dashes(name)];
  let pipe = '';
  for (const p of t.params) {
    if (p.kind === 'files') parts.push(...p.v.map(quote));
    else if (p.kind === 'text') pipe = `echo ${quote(p.v)} | `;
    else if (p.kind === 'bool') { if (p.v) parts.push(`--${dashes(p.k)}`); }
    else parts.push(`--${dashes(p.k)}`, p.kind === 'list' ? p.v.join(',') : String(p.v));
  }
  if (t.out) parts.push('-o', t.out);
  return pipe + parts.join(' ');
}

export function api(id: string, t: Way) {
  const files = t.params.flatMap((p) => (p.kind === 'files' ? p.v : []));
  const up = files.map((n, i) => `PUT /api/v1/files/raw?name=${n}\n  → f_${i + 1}\n`).join('');
  return `${up}POST /api/v1/tools/${id}/run\n${JSON.stringify({ params: args(t), wait_seconds: 60 }, null, 2)}`;
}

export const mcp = (id: string, t: Way) => `dogubako_run_tool\n${JSON.stringify({ tool: id, arguments: args(t) }, null, 2)}`;
