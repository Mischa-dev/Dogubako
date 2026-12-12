import { createHash } from 'node:crypto';
import { readFile, readdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Plugin } from 'vite';

const swSource = fileURLToPath(new URL('./offline-worker.js', import.meta.url));
const digest = (bytes: string | Buffer) => createHash('sha256').update(bytes).digest('hex');

/** Hash the files actually written, after Vite has emitted every worker and codec. */
export function offlinePlugin(): Plugin {
  let dist: string;
  return {
    name: 'dogubako-offline-edition',
    apply: (_config, env) => env.command === 'build' && env.mode === 'browser',
    enforce: 'post',
    configResolved(config) { dist = resolve(config.root, config.build.outDir); },
    async writeBundle() {
      const paths = ['index.html', 'favicon.svg', 'apple-touch-icon.png', 'icon-192.png', 'icon-512.png', 'manifest.webmanifest'];
      async function list(folder: string) {
        for (const entry of await readdir(resolve(dist, folder), { withFileTypes: true })) {
          const path = folder + '/' + entry.name;
          if (entry.isDirectory()) await list(path);
          else if (entry.isFile()) paths.push(path);
        }
      }
      await list('assets');
      await list('licenses');
      const assets: { path: string; bytes: number; hash: string }[] = [];
      let total = 0;
      for (const path of paths.sort()) {
        const bytes = await readFile(resolve(dist, path));
        assets.push({ path, bytes: bytes.length, hash: digest(bytes) });
        total += bytes.length;
      }
      const worker = await readFile(swSource, 'utf8');
      const revision = digest(JSON.stringify(assets) + worker);
      const manifest = { revision, bytes: total, count: assets.length };
      await writeFile(resolve(dist, 'offline.json'), JSON.stringify(manifest));
      await writeFile(resolve(dist, 'offline-worker.js'), worker.replace('__DOGUBAKO_DISTRIBUTION__', () => JSON.stringify({ manifest, assets })));
    },
  };
}
