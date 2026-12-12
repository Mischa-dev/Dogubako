// Upstream's Emscripten glue is a classic script that accepts a Module object.
// Wrap it at build time so each invocation gets its own memory-only filesystem.
import { createRequire } from 'node:module';
import { readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import type { Plugin } from 'vite';

const moduleId = 'virtual:dogubako-poppler';
export function popplerPlugin(): Plugin {
  return {
    name: 'dogubako-poppler',
    resolveId(id) { if (id === moduleId) return '\0' + moduleId; },
    load(id) {
      if (id !== '\0' + moduleId) return;
      const dir = dirname(createRequire(import.meta.url).resolve('@ai-ecoverse/wasm-poppler/package.json'));
      const fonts = readdirSync(join(dir, 'share/fonts')).filter(n => n.endsWith('.pfb')).sort();
      const fontImports = fonts.map((name, i) =>
        `import f${i} from ${JSON.stringify(join(dir, 'share/fonts', name) + '?url')}`).join('\n');
      const fontMap = fonts.map((name, i) => `${JSON.stringify(name)}: f${i}`).join(',');
      // Use MEMFS on every host, including when running worker tests under Node.
      const glue = readFileSync(join(dir, 'bin/poppler-multicall'), 'utf8')
        .replace(/var ENVIRONMENT_IS_NODE=[^;]+;/, 'var ENVIRONMENT_IS_NODE=false;');
      return `${fontImports}
        export const fontUrls = {${fontMap}};
        export { default as wasmUrl } from ${JSON.stringify(join(dir, 'bin/poppler-multicall.wasm') + '?url')};
        export function start(Module) {
          Module.preRun = () => { ENV.POPPLER_FONTSDIR = '/fonts'; };
          ${glue}
          return Module;
        }`;
    },
  };
}
