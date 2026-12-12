import { describe, expect, it, vi } from 'vitest';
import { mountFolders } from '../lib/browser/folders';
import { BrowserBackend } from '../lib/backend/browser';
import { browserCatalog } from '../lib/browserCatalog';
import type { WorkerRequest } from '../lib/browser/protocol';

describe('folder selection', () => {
  it('rejects oversized snapshots before reading the first file', async () => {
    const arrayBuffer = vi.fn();
    const handle = {
      name: 'chosen',
      async *values() {
        for (const [name, size] of [['small', 10], ['large', 128 * 1024 ** 2]]) {
          yield { kind: 'file', name, getFile: async () => ({ name, size, arrayBuffer }) };
        }
      },
    } as unknown as FileSystemDirectoryHandle;
    await expect(mountFolders(new Map([['path', handle]]), 0)).rejects.toMatchObject({ code: 'limit_exceeded' });
    expect(arrayBuffer).not.toHaveBeenCalled();
  });

  it('rejects a sibling or literal filesystem path even after a folder was chosen', async () => {
    let catalog: WorkerRequest | undefined;
    const worker = { terminate() {}, addEventListener() {}, onmessage: undefined as undefined | ((event: unknown) => void),
      postMessage(request: WorkerRequest) {
        if (request.action !== 'catalog') return;
        catalog = request;
        this.onmessage?.({ data: { kind: 'catalog', version: 'test', tools: browserCatalog(['files.manifest']) } });
      },
    };
    const backend = await BrowserBackend.open(() => worker as unknown as Worker);
    const ref = backend.acceptFolder({ name: 'chosen' } as FileSystemDirectoryHandle);
    expect(backend.pathLabel(ref)).toEqual('chosen');
    for (const path of ['/folders/0/chosen', '/outside', ref + '/..']) {
      const job = await backend.run('files.manifest', { path }).done;
      expect(job.error).toMatchObject({ code: 'invalid_input', param: 'path' });
    }
    expect(catalog).toMatchObject({ action: 'catalog' });
  });
});
