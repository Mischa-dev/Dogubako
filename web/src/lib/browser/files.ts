import type { ToolInfo } from '../types';

/** Browser file capabilities reflect the codecs and read-only snapshots available in WASI. */
export function refineFiles(tool: ToolInfo): ToolInfo {
  if (tool.id.startsWith('files.') && tool.params.some(p => p.type === 'path')) {
    return { ...tool, params: tool.params.filter(p => p.name !== 'follow_symlinks') };
  }
  const descriptions: Record<string, string> = {
    'files.archive_create': 'Pack files into ZIP, 7z, tar, tar.gz, tar.bz2, tar.xz or tar.zst. ZIP and 7z support encryption.',
    'files.archive_extract': 'Safely unpack ZIP, 7z, tar and compressed files in this browser. Supports gzip, bzip2, xz and Zstandard.',
    'files.archive_list': 'Inspect ZIP, 7z, tar and compressed files in this browser. View sizes, compression ratios, dates and suspicious entries.',
  };
  const description = descriptions[tool.id];
  if (!description) return tool;
  return { ...tool, description, params: tool.params.map(p => {
    if (p.name === 'input' && p.type === 'file') return { ...p, accept: p.accept?.filter(ext => ext !== '.rar') };
    if (p.name === 'password' && tool.id === 'files.archive_list') return { ...p, description: 'For 7z archives with encrypted headers.' };
    if (p.name === 'password') return { ...p, description: 'Password for encrypted ZIP or 7z archives.' };
    if (p.name === 'level' && p.type === 'integer') return {
      ...p,
      description: 'ZIP 0 stores files. Deflate, bzip2, gzip and xz use 1–9. Zstandard uses 1–22. Browser 7z uses 0–6.',
      max_if: [...(p.max_if ?? []), { param: 'format', values: ['7z'], max: 6 }],
    };
    return p;
  }) };
}
