#!/usr/bin/env node
// Wrap a built browser edition (web/dist-browser) into unpacked extensions and ZIPs
// for Chrome/Edge and Firefox.
//
//   node apps/browser-extension/build.mjs [--app web/dist-browser] [--out build/browser-extension]
//
// Output: <out>/chrome/ and <out>/firefox/ (load these unpacked), plus
// <out>/dogubako-extension-chrome-<version>.zip and ...-firefox-<version>.zip.
import { cp, mkdir, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '../..');
const args = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 && args[i + 1] ? resolve(args[i + 1]) : fallback;
};
const app = opt('app', join(root, 'web/dist-browser'));
const out = opt('out', join(root, 'build/browser-extension'));

if (!existsSync(join(app, 'index.html'))) {
  console.error(`No browser edition at ${app}. Build it first: npm run build:browser --prefix web`);
  process.exit(1);
}

/** The hosted site's offline copy and host headers mean nothing inside an extension. */
const SKIP = new Set(['offline-worker.js', 'offline.json', '_headers', '_redirects']);

const base = JSON.parse(await readFile(join(here, 'manifest.json'), 'utf8'));
const webVersion = JSON.parse(await readFile(join(root, 'web/package.json'), 'utf8')).version;

const targets = {
  chrome: (m) => ({ ...m, background: { service_worker: 'background.js' } }),
  firefox: (m) => {
    const { minimum_chrome_version: _c, version_name: _v, ...rest } = m;
    return {
      ...rest,
      background: { scripts: ['background.js'] },
      browser_specific_settings: {
        gecko: {
          id: 'extension@dogubako.app',
          strict_min_version: '140.0',
          data_collection_permissions: { required: ['none'] },
        },
      },
    };
  },
};

async function sizeOf(dir) {
  let total = 0;
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    total += e.isDirectory() ? await sizeOf(p) : (await stat(p)).size;
  }
  return total;
}

async function zipDir(dir, file) {
  // fflate is already a dependency of the web app.
  const fflatePath = join(root, 'web/node_modules/fflate/esm/index.mjs');
  if (!existsSync(fflatePath)) { console.warn('fflate not installed (npm ci --prefix web); skipping ZIP'); return; }
  const { zipSync } = await import(pathToFileURL(fflatePath).href);
  const entries = {};
  const walk = async (d) => {
    for (const e of await readdir(d, { withFileTypes: true })) {
      const p = join(d, e.name);
      if (e.isDirectory()) await walk(p);
      else entries[relative(dir, p).split('\\').join('/')] = [new Uint8Array(await readFile(p)), { level: /\.(wasm|bin|png|woff2?)(\.\d+)?$/.test(e.name) ? 6 : 9 }];
    }
  };
  await walk(dir);
  await writeFile(file, zipSync(entries));
}

await mkdir(out, { recursive: true });
for (const [name, shape] of Object.entries(targets)) {
  const dest = join(out, name);
  await rm(dest, { recursive: true, force: true });
  await cp(join(here, 'src'), dest, { recursive: true });
  await cp(app, join(dest, 'app'), { recursive: true, filter: (src) => !SKIP.has(relative(app, src)) });
  const manifest = shape({ ...base, description: base.description });
  await writeFile(join(dest, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  const zip = join(out, `dogubako-extension-${name}-${base.version}.zip`);
  await zipDir(dest, zip);
  const mb = (await sizeOf(dest)) / 1024 / 1024;
  console.log(`${name}: ${relative(root, dest)} (${mb.toFixed(1)} MB unpacked, app ${webVersion})${existsSync(zip) ? `, ${relative(root, zip)}` : ''}`);
}
