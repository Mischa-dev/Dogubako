import { readFile, readdir, rm, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import type { Plugin } from 'vite';

/** Cloudflare Pages rejects any file over 25 MiB. Stay a little under it. */
export const PART_BYTES = 24 * 1024 * 1024;

/**
 * Split oversized assets of the standalone build into numbered parts and mark
 * every reference with `#parts=N`, which `fetchAsset` reassembles. Runs before
 * the offline plugin, so the offline copy lists the parts.
 */
export function splitAssetsPlugin(limit = PART_BYTES): Plugin {
  let dist: string;
  return {
    name: 'dogubako-split-assets',
    apply: (_config, env) => env.command === 'build' && env.mode === 'browser',
    enforce: 'post',
    configResolved(config) { dist = resolve(config.root, config.build.outDir); },
    // writeBundle hooks run in parallel by default; the offline plugin must hash the result.
    writeBundle: { sequential: true, async handler() {
      const folder = resolve(dist, 'assets');
      const names = await readdir(folder);
      const split = new Map<string, number>();
      for (const name of names) {
        const bytes = await readFile(resolve(folder, name));
        if (bytes.length <= limit) continue;
        const parts = Math.ceil(bytes.length / limit);
        for (let i = 0; i < parts; i++) await writeFile(resolve(folder, `${name}.${i}`), bytes.subarray(i * limit, (i + 1) * limit));
        await rm(resolve(folder, name));
        split.set(name, parts);
      }
      if (!split.size) return;
      const found = new Set<string>();
      for (const name of names.filter(n => n.endsWith('.js'))) {
        const path = resolve(folder, name);
        let code = await readFile(path, 'utf8');
        const before = code;
        for (const [asset, parts] of split) {
          if (!code.includes(asset)) continue;
          code = code.replaceAll(asset, `${asset}#parts=${parts}`);
          found.add(asset);
        }
        if (code !== before) await writeFile(path, code);
      }
      const missing = [...split.keys()].filter(asset => !found.has(asset));
      if (missing.length) throw new Error('Split assets with no reference to mark: ' + missing.join(', '));
    } },
  };
}
