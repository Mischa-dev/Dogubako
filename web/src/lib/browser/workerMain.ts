import { handlers, refine } from './registry';
import { loadEngine, provideEngine, rustTools } from './text';
import { engineUsage } from './usage';
import { retiredTool } from '../toolAliases';
import type { WorkerRequest, WorkerReply } from './protocol';
import type { ToolErrorView } from '../types';

const reply = (message: WorkerReply) => self.postMessage(message);
// Beyond this, the worker is replaced after the run so its heap is released.
const REUSE_LIMIT = 16 * 1024 * 1024;

function reusable(data: WorkerRequest) {
  if (data.action !== 'run' || engineUsage.heavy || data.folders?.size) return false;
  let bytes = 0;
  for (const file of data.files.values()) bytes += file.size;
  return bytes <= REUSE_LIMIT;
}

export async function handle(data: WorkerRequest) {
  try {
    if (data.action === 'catalog') {
      const { browserCatalog, browserCatalogVersion } = await import('../browserCatalog');
      // Retired ids still run (see text.ts) but are not listed.
      const ids = Array.from(handlers.keys()).filter(id => !retiredTool(id));
      const tools = browserCatalog(ids).map(refine).filter(tool =>
        data.folders || !tool.params.some(p => p.type === 'path'));
      reply({ kind: 'catalog', version: browserCatalogVersion, tools });
      return;
    }
    if (data.action === 'warm') {
      // A failure here is reported by the first run that needs the engine.
      loadEngine().then(module => reply({ kind: 'engine', module }), () => {});
      return;
    }
    if (data.engine) provideEngine(data.engine);
    const handler = handlers.get(data.toolId);
    if (!handler) throw new Error('This tool is unavailable in the browser edition.');
    engineUsage.heavy = !rustTools.has(data.toolId);
    let lastUpdate = -Infinity;
    const result = await handler(data.params, {
      onProgress(update) {
        const now = performance.now();
        if (now - lastUpdate >= 100 || update.progress === 1) {
          lastUpdate = now;
          reply({ kind: 'progress', update });
        }
      },
      folders: data.folders,
      file(ref) {
        const file = typeof ref === 'string' && data.files.get(ref);
        if (!file) throw new Error('The selected file is no longer in this tab.');
        return file;
      },
    });
    reply({ kind: 'result', result, reusable: reusable(data) });
  } catch (cause) {
    const e = cause as Partial<ToolErrorView> | null;
    reply({ kind: 'error', error: {
      code: e?.code ?? 'failed',
      message: e?.message ?? String(cause),
      param: e?.param, hint: e?.hint, dependency: e?.dependency,
    }, reusable: reusable(data) });
  }
}
