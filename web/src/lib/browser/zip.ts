import { Zip, ZipPassThrough } from 'fflate';

/** Download folders from multi-output jobs using a streaming, store-only ZIP. */
export async function zipFiles(files: { file: Blob; path: string }[]) {
  const parts: BlobPart[] = [];
  const zip = new Zip((err, bytes) => {
    if (err) throw err;
    parts.push(new Uint8Array(bytes));
  });
  const names = new Set<string>();
  for (const { file, path } of files) {
    const clean = path.replaceAll('\\', '/').split('/').filter(s => s && s !== '..' && s !== '.').join('/').replace(/^[a-z]:/i, '_') || 'file';
    let name = clean;
    for (let n = 2; names.has(name); n++) name = clean.replace(/(\.[^/.]+)?$/, (ext) => ` (${n})${ext}`);
    names.add(name);
    const entry = new ZipPassThrough(name);
    zip.add(entry);
    const reader = file.stream().getReader();
    try {
      while (true) {
        const { done, value } = await reader.read();
        entry.push(value ?? new Uint8Array(), done);
        if (done) break;
      }
    } finally { reader.releaseLock(); }
  }
  zip.end();
  return new Blob(parts, { type: 'application/zip' });
}
