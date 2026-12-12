// Read the model shipped with the exact Cargo.lock version of rustface. This
// also works with vendored dependencies and non-default Cargo home directories.
import { writeRustNotices } from './wasm-licenses.mjs';
import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve, dirname } from 'node:path';
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const metadata = JSON.parse(Buffer.concat(chunks).toString());
const packages = metadata.packages;
const rustface = packages.find(p => p.name === 'rustface' && p.version === '0.1.7');
if (!rustface) throw new Error('Pinned rustface package is missing from Cargo metadata.');
const bytes = await readFile(resolve(dirname(rustface.manifest_path), 'model/seeta_fd_frontal_v1.0.bin'));
if (createHash('sha256').update(bytes).digest('hex') !== 'c4619d066ed35e84d9a8e842860b0dff567aba0cbb139881075538761db3ff5d') {
  throw new Error('The bundled SeetaFace model does not match the Dogubako model catalog.');
}
await writeFile(new URL('../src/lib/browser/assets/seeta-face.bin', import.meta.url), bytes);
await writeRustNotices(metadata);
