// Validate the actual static distribution, including byte-for-byte license
// copies and the manifest cached for disconnected use.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { access, readFile, readdir } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const web = fileURLToPath(new URL('../', import.meta.url));
const [mode, output] = process.argv.slice(2);
assert(['native', 'browser'].includes(mode), 'Pass native or browser');
const dist = resolve(web, output || (mode === 'browser' ? 'dist-browser' : 'dist'));
await access(resolve(dist, 'index.html'));
if (mode === 'native') {
  await assert.rejects(access(resolve(dist, 'licenses')), { code: 'ENOENT' });
  assert(!(await readdir(resolve(dist, 'assets'))).some(name => /^(?:ffmpeg-core|tesseract-core|dogubako)-.*\.wasm$/.test(name)));
} else {
  const offline = await readFile(resolve(dist, 'offline-worker.js'), 'utf8');
  async function verify(name, original) {
    const path = 'licenses/' + name;
    const data = await readFile(resolve(dist, path));
    assert(data.length > 0, path);
    if (original) assert.deepEqual(data, await readFile(resolve(web, original)), path);
    assert(offline.includes(JSON.stringify({ path, bytes: data.length, hash: createHash('sha256').update(data).digest('hex') })), 'Missing cached license: ' + path);
    return data.toString();
  }
  await verify('Dogubako-LICENSE', '../LICENSE');
  await verify('THIRD_PARTY_NOTICES.md', '../THIRD_PARTY_NOTICES.md');
  await verify('fonts/DejaVuSans-LICENSE.txt', '../crates/tools-image/assets/DejaVuSans-LICENSE.txt');
  for (const path of [
    '@imagemagick/magick-wasm/NOTICE', '@mssio/qpdf-wasm/THIRD_PARTY_NOTICES.md',
    '@bjorn3/browser_wasi_shim/LICENSE-APACHE', '@ai-ecoverse/wasm-poppler/share/fonts/COPYING',
    'pandoc-wasm/LICENSE', 'tesseract.js-core/LICENSE', '@fontsource-variable/instrument-sans/LICENSE',
  ]) await verify('npm/' + path, 'node_modules/' + path);
  assert.match(await verify('Rust-dependencies.txt'), /rustface 0\.1\.7/);
  assert.match(await verify('SOURCES.txt'), /https:\/\/github\.com\/Mischa-dev\/Dogubako/);
  await verify('browser-components.txt', 'browser-licenses/browser-components.txt');
  await verify('ffmpeg-core.txt', 'browser-licenses/ffmpeg-core.txt');
}
console.log('Verified ' + mode + ' distribution licensing.');
