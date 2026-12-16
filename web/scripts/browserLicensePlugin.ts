// Vite emits these files only for the standalone distribution. Creating
// assets in generateBundle lets the offline manifest hash the final bytes.
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import type { Plugin } from 'vite';

interface LockedPackage { version?: string; dev?: boolean; license?: string; resolved?: string }

export function browserLicensePlugin(): Plugin {
  let web: string;
  return {
    name: 'dogubako-browser-licenses',
    apply: (_config, env) => env.command === 'build' && env.mode === 'browser',
    configResolved(config) { web = config.root; },
    generateBundle() {
      const repo = resolve(web, '..');
      const emit = (name: string, source: Buffer | string) => this.emitFile({ type: 'asset', fileName: 'licenses/' + name, source });
      const file = (name: string, path: string) => emit(name, readFileSync(path));
      file('Dogubako-LICENSE', join(repo, 'LICENSE'));
      file('THIRD_PARTY_NOTICES.md', join(repo, 'THIRD_PARTY_NOTICES.md'));
      file('Rust-dependencies.txt', join(web, 'src/lib/browser/assets/rust-licenses.txt'));
      file('fonts/DejaVuSans-LICENSE.txt', join(repo, 'crates/tools-image/assets/DejaVuSans-LICENSE.txt'));
      for (const name of readdirSync(join(web, 'browser-licenses')).sort()) {
        file(name, join(web, 'browser-licenses', name));
      }

      let revision = process.env.GITHUB_SHA ?? '';
      try {
        // A local checkout has precedence over a CI variable from another repo.
        revision = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: repo, stdio: ['ignore', 'pipe', 'ignore'] }).toString().trim();
        if (execFileSync('git', ['status', '--porcelain', '--untracked-files=normal'], { cwd: repo }).length) revision += ' (local changes)';
      } catch { /* Source archives may have no Git metadata. */ }
      const sha = revision.match(/^[0-9a-f]{40}(?: |$)/i)?.[0].trim();
      const source = 'https://github.com/Mischa-dev/Dogubako';
      const index = [
        'Dogubako standalone browser edition',
        sha ? 'Source revision: ' + source + '/tree/' + sha + (revision.includes('local changes') ? ' (with local changes)' : '') : 'Source: ' + source,
        'Rust package source archives and license texts: Rust-dependencies.txt',
        'Native bindings, model data and browser engine source: browser-components.txt',
        '',
        'Production npm packages from package-lock.json',
      ];
      const lock = JSON.parse(readFileSync(join(web, 'package-lock.json'), 'utf8')) as { packages: Record<string, LockedPackage> };
      for (const [path, pkg] of Object.entries(lock.packages).sort(([a], [b]) => a.localeCompare(b, 'en'))) {
        if (!path || pkg.dev || !path.startsWith('node_modules/')) continue;
        const name = path.slice('node_modules/'.length);
        index.push('', name + ' ' + pkg.version + ' (' + (pkg.license || 'see package') + ')', pkg.resolved ?? '');
        const dir = join(web, path);
        const notices = readdirSync(dir, { withFileTypes: true }).filter(entry =>
          entry.isFile() && /^(?:licen[sc]e|notice|third[-_]party[-_]notices|copying|copyright)(?:$|[-._])/i.test(entry.name));
        for (const { name: notice } of notices) file('npm/' + name + '/' + notice, join(dir, notice));
        if (name === '@ai-ecoverse/wasm-poppler') {
          for (const doc of ['COPYING', 'README']) file('npm/' + name + '/share/fonts/' + doc, join(dir, 'share/fonts', doc));
        }
      }
      emit('SOURCES.txt', index.join('\n') + '\n');
    },
  };
}
