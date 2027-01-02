import { beforeEach, expect, it, vi } from 'vitest';
import { BrowserBackend } from '../lib/backend/browser';
import type { WorkerReply, WorkerRequest } from '../lib/browser/protocol';
import { browserCatalog } from '../lib/browserCatalog';

class FakeWorker {
  onmessage?: ((event: { data: WorkerReply }) => void) | null;
  listeners: ((event: { data: WorkerReply }) => void)[] = [];
  terminate = vi.fn();
  postMessage(request: WorkerRequest) {
    if (request.action === 'catalog') {
      queueMicrotask(() => this.reply({ kind: 'catalog', version: 'test', tools: browserCatalog(['pdf.protect', 'text.case']) }));
    }
    if (request.action === 'warm') this.warmed = true;
    else this.request = request;
  }
  addEventListener(_type: 'message', listener: (event: { data: WorkerReply }) => void) { this.listeners.push(listener); }
  warmed = false;
  request?: WorkerRequest;
  reply(data: WorkerReply) {
    for (const listener of this.listeners) listener({ data });
    this.onmessage?.({ data });
  }
}

/** The catalog worker stays open as the idle, warming worker. Each test starts with a busy one. */
async function open() {
  const workers: FakeWorker[] = [];
  const backend = await BrowserBackend.open(() => {
    const worker = new FakeWorker();
    workers.push(worker);
    return worker as unknown as Worker;
  });
  expect(workers[0].terminate).not.toHaveBeenCalled();
  expect(workers[0].warmed).toBe(true);
  // Occupy the idle worker so each test's run gets a new worker at index 1.
  const busy = backend.run('text.case', { text: 'x' });
  return { workers, backend, busy };
}

beforeEach(() => { localStorage.clear(); });

it('sends only selected files, omits passwords from jobs, reuses outputs and releases URLs on deletion', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['a'], 'selected.pdf'), new File(['b'], 'other.pdf')]);
  const run = backend.run('pdf.protect', { input: pdf.ref, password: 'test password' });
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
  const run = backend.run('pdf.protect', { input: pdf.ref }, { ephemeral: true });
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
  const job = await backend.run('pdf.protect', { input: pdf.ref }).done;
  expect(job).toMatchObject({ status: 'failed', error: { param: 'input', code: 'invalid_input' } });
  expect(workers).toHaveLength(1);
});


it('keeps the worker alive across progress messages and forwards them as running jobs', async () => {
  const { backend, workers } = await open();
  const [pdf] = await backend.uploadFiles([new File(['PDF'], 'progress.pdf')]);
  const onUpdate = vi.fn();
  const run = backend.run('pdf.protect', { input: pdf.ref }, { onUpdate });
  workers[1].reply({ kind: 'progress', update: { progress: 0.25, message: 'Reading pages' } });
  await Promise.resolve();
  expect(onUpdate).toHaveBeenLastCalledWith(expect.objectContaining({
    status: 'running', progress: 0.25, message: 'Reading pages',
  }));
  expect(workers[1].terminate).not.toHaveBeenCalled();
  workers[1].reply({ kind: 'result', result: {} });
  expect((await run.done).status).toBe('succeeded');
  // The reply did not say the worker was reusable, so it is released.
  expect(workers[1].terminate).toHaveBeenCalledOnce();
});

it('reuses a light worker, shares the compiled engine and retires heavy workers', async () => {
  const { backend, workers, busy } = await open();
  const module = {} as WebAssembly.Module;
  workers[0].reply({ kind: 'engine', module });
  workers[0].reply({ kind: 'result', result: { text: 'X' }, reusable: true });
  await busy.done;
  expect(workers[0].terminate).not.toHaveBeenCalled();

  const light = backend.run('text.case', { text: 'y' });
  expect(workers).toHaveLength(1);
  const request = workers[0].request;
  expect(request?.action === 'run' && request.engine).toBe(module);
  workers[0].reply({ kind: 'error', error: { code: 'invalid_input', message: 'bad' }, reusable: true });
  expect((await light.done).status).toBe('failed');
  expect(workers[0].terminate).not.toHaveBeenCalled();

  const heavy = backend.run('text.case', { text: 'z' });
  workers[0].reply({ kind: 'result', result: {}, reusable: false });
  await heavy.done;
  expect(workers[0].terminate).toHaveBeenCalledOnce();

  // A new worker starts with the engine compiled by the first one.
  void backend.run('text.case', { text: 'w' });
  const fresh = workers[1].request;
  expect(fresh?.action === 'run' && fresh.engine).toBe(module);
});

it('counts unsaved outputs and runs in progress, ignoring live previews', async () => {
  const { backend, workers, busy } = await open();
  expect(backend.unsavedWork()).toEqual({ files: 0, running: 1 });
  workers[0].reply({ kind: 'result', result: { artifacts: [{ name: 'a.txt', blob: new Blob(['a']) }] }, reusable: true });
  const job = await busy.done;
  expect(backend.unsavedWork()).toEqual({ files: 1, running: 0 });

  const preview = backend.run('text.case', { text: 'p' }, { ephemeral: true });
  workers[0].reply({ kind: 'result', result: { artifacts: [{ name: 'p.txt', blob: new Blob(['p']) }] }, reusable: true });
  await preview.done;
  expect(backend.unsavedWork().files).toBe(1);

  backend.markSaved(job.result!.artifacts[0].id);
  expect(backend.unsavedWork().files).toBe(0);
});
