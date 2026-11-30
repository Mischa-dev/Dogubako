import { browserCatalog, browserCatalogVersion } from '../browserCatalog';
import { handlers, refine } from './registry';
import type { WorkerRequest, WorkerReply } from './protocol';
import type { ToolErrorView } from '../types';

const reply = (message: WorkerReply) => self.postMessage(message);

self.onmessage = async ({ data }: MessageEvent<WorkerRequest>) => {
  try {
    if (data.action === 'catalog') {
      const tools = browserCatalog(handlers.keys()).map(refine).filter(tool =>
        data.folders || !tool.params.some(p => p.type === 'path'));
      reply({ kind: 'catalog', version: browserCatalogVersion, tools });
      return;
    }
    const handler = handlers.get(data.toolId);
    if (!handler) throw new Error('This tool is unavailable in the browser edition.');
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
    reply({ kind: 'result', result });
  } catch (cause) {
    const e = cause as Partial<ToolErrorView> | null;
    reply({ kind: 'error', error: {
      code: e?.code ?? 'failed',
      message: e?.message ?? String(cause),
      param: e?.param, hint: e?.hint, dependency: e?.dependency,
    } });
  }
};
