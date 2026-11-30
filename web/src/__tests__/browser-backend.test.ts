import { beforeEach, expect, it, vi } from 'vitest';
import { BrowserBackend } from '../lib/backend/browser';
import type { WorkerReply, WorkerRequest } from '../lib/browser/protocol';
import { browserCatalog } from '../lib/browserCatalog';

class FakeWorker {
  onmessage?: (event: { data: WorkerReply }) => void;
  terminate = vi.fn();
  postMessage(request: WorkerRequest) {
    if (request.action === 'catalog') {
      queueMicrotask(() => this.reply({ kind: 'catalog', version: 'test', tools: browserCatalog(['pdf.unlock']) }));
    }
    this.request = request;
  }
  request?: WorkerRequest;
  reply(data: WorkerReply) { this.onmessage?.({ data }); }
}

async function open() {
  const workers: FakeWorker[] = [];
  const backend = await BrowserBackend.open(() => {
    const worker = new FakeWorker();
    workers.push(worker);
    return worker as unknown as Worker;
  });
  expect(workers[0].terminate).toHaveBeenCalledOnce();
  return { workers, backend };
}

beforeEach(() => { localStorage.clear(); });

it('sends only selected files, omits passwords from jobs, reuses outputs and releases URLs on deletion', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['a'], 'selected.pdf'), new File(['b'], 'other.pdf')]);
  const run = backend.run('pdf.unlock', { input: pdf.ref, password: 'test password' });
  const request = workers[1].request;
  if (request?.action !== 'run') throw new Error('Missing run');
  expect([...request.files.keys()]).toEqual([pdf.ref]);
  expect(request.params.password).toBe('test password');
  workers[1].reply({ kind: 'result', result: { artifacts: [{ name: 'out.pdf', blob: new Blob(['PDF'], { type: 'application/pdf' }) }] } });
  const job = await run.done;
  expect(job.status).toBe('succeeded');
  expect(job.params).toEqual({ input: pdf.ref });
  const artifact = job.result!.artifacts[0];
  expect(await backend.describeFile(artifact.id!)).toMatchObject({ name: 'out.pdf', size: 3 });
  const create = vi.fn(() => 'blob:output');
  const revoke = vi.fn();
  vi.stubGlobal('URL', Object.assign(class extends URL {}, { createObjectURL: create, revokeObjectURL: revoke }));
  try {
    expect(backend.artifactUrl(artifact)).toBe('blob:output');
    expect(backend.artifactUrl(artifact)).toBe('blob:output');
    expect(create).toHaveBeenCalledOnce();
    await backend.deleteJob(job.id);
    expect(revoke).toHaveBeenCalledWith('blob:output');
    expect(await backend.listJobs()).toEqual([]);
    expect((await backend.listFiles()).files.map(f => f.name)).toEqual(['selected.pdf','other.pdf']);
  } finally { vi.unstubAllGlobals(); }
});

it('terminates a synchronous job on cancel and prevents stale completion', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['a'], 'doc.pdf')]);
  const run = backend.run('pdf.unlock', { input: pdf.ref }, { ephemeral: true });
  await run.cancel();
  workers[1].reply({ kind: 'result', result: {} });
  expect((await run.done).status).toBe('cancelled');
  expect(workers[1].terminate).toHaveBeenCalledOnce();
  expect(await backend.listJobs()).toHaveLength(0);
  expect((await backend.listFiles()).files).toHaveLength(1);
});

it('fails on a stale file reference before starting another worker', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['a'], 'doc.pdf')]);
  await backend.deleteFile(pdf.ref);
  const job = await backend.run('pdf.unlock', { input: pdf.ref }).done;
  expect(job).toMatchObject({ status: 'failed', error: { param: 'input', code: 'invalid_input' } });
  expect(workers).toHaveLength(1);
});


it('keeps the worker alive across progress messages and forwards them as running jobs', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['PDF'], 'progress.pdf')]);
  const onUpdate = vi.fn();
  const run = backend.run('pdf.unlock', { input: pdf.ref }, { onUpdate });
  workers[1].reply({ kind: 'progress', update: { progress: 0.25, message: 'Reading pages' } });
  await Promise.resolve();
  expect(onUpdate).toHaveBeenLastCalledWith(expect.objectContaining({
    status: 'running', progress: 0.25, message: 'Reading pages',
  }));
  expect(workers[1].terminate).not.toHaveBeenCalled();
  workers[1].reply({ kind: 'result', result: {} });
  expect((await run.done).status).toBe('succeeded');
  expect(workers[1].terminate).toHaveBeenCalledOnce();
});
