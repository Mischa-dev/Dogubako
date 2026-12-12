// Build attribution from the same pinned source packages as the WASI module.
// Deduplicate license text shared verbatim by many crates while keeping each
// crate's source, license expression, and notice-file attribution.
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { writeFile } from 'node:fs/promises';
import { dirname, join, relative, resolve } from 'node:path';

const noticeName = /^(?:unlicen[sc]e|licen[sc]es?|copying|copyright|notice|patents)(?:$|[-._ ])/i;

export async function writeRustNotices(metadata) {
  const packages = new Map(metadata.packages.map(p => [p.id, p]));
  const nodes = new Map(metadata.resolve.nodes.map(n => [n.id, n]));
  const root = metadata.packages.find(p => p.name === 'dogubako-browser');
  const ids = new Set([root.id]);
  for (const id of ids) {
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some(k => k.kind === null || k.kind === 'normal')) ids.add(dep.pkg);
    }
  }

  const texts = new Map();
  const index = [];
  const collect = (path, label) => {
    const data = readFileSync(path);
    const hash = createHash('sha256').update(data).digest('hex');
    if (!texts.has(hash)) texts.set(hash, data);
    return label + ' [' + hash + ']';
  };
  const crates = [...ids].map(id => packages.get(id)).filter(p => p.source)
    .sort((a, b) => (a.name + a.version).localeCompare(b.name + b.version, 'en'));
  for (const pkg of crates) {
    const dir = dirname(pkg.manifest_path);
    const paths = new Set();
    function include(subdir, all = false) {
      for (const item of readdirSync(join(dir, subdir), { withFileTypes: true })) {
        const path = join(subdir, item.name);
        if (item.isFile() && (all || noticeName.test(item.name))) paths.add(path);
        if (item.isDirectory() && (all || /^licenses?$/i.test(item.name))) include(path, true);
      }
    }
    include('');
    if (pkg.license_file) paths.add(relative(dir, resolve(dir, pkg.license_file)));
    // These bundled C sources carry notices independent of the Rust wrapper.
    if (pkg.name === 'webrtc-vad') include('resources/libfvad');
    if (pkg.name === 'liblzma-sys') {
      const vendor = readdirSync(dir).find(n => n === 'xz');
      if (vendor) include(vendor);
    }
    const source = pkg.source.startsWith('registry+')
      ? 'https://crates.io/api/v1/crates/' + pkg.name + '/' + pkg.version + '/download'
      : pkg.source;
    index.push([pkg.name + ' ' + pkg.version + ' (' + (pkg.license ?? 'see package source') + ')', source,
      ...[...paths].sort().map(p => collect(join(dir, p), p))].join('\n'));
  }
  const info = ['Rust dependencies resolved for Dogubako’s wasm32-wasip1 worker\n',
    ...index, '\nLICENSE AND NOTICE TEXTS\n'];
  const output = [Buffer.from(info.join('\n\n'))];
  for (const [hash, data] of texts) output.push(Buffer.from('\n\n[' + hash + ']\n'), data);
  await writeFile(new URL('../src/lib/browser/assets/rust-licenses.txt', import.meta.url), Buffer.concat(output));
}
