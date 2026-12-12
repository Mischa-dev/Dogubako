import type { Artifact, FileView, JobView, Status, ToolErrorView, ToolInfo } from '../types';
import { directoryPicker } from '../browser/folders';
import { readJson } from '../storage';
import { triggerDownload } from './http';
import type { Backend, FileRef, RunHandle, RunOptions } from './types';
import type { WorkerReply, WorkerRequest } from '../browser/protocol';
import type { BrowserProgress, BrowserResult } from '../browser/types';

const MiB = 1024 * 1024;
const SESSION_LIMIT = 512 * MiB;
const INPUT_LIMIT = 128 * MiB;
const now = () => Math.floor(Date.now() / 1000);
const newWorker = () => new Worker(new URL('../browser/worker.ts', import.meta.url), { type: 'module' });

interface StoredFile {
  file: File;
  view: FileView;
  url?: string;
}

/** A run owns its worker until it settles. Termination interrupts synchronous Wasm and releases its heap. */
type TerminalReply = Exclude<WorkerReply, { kind: 'progress' } | { kind: 'engine' }>;
function execute(
  worker: Worker, request: WorkerRequest, signal: AbortSignal,
  onProgress?: (update: BrowserProgress) => void,
): Promise<TerminalReply> {
  return new Promise<TerminalReply>((resolve, reject) => {
    const abort = () => reject(signal.reason);
    signal.addEventListener('abort', abort, { once: true });
    worker.onmessage = ({ data }: MessageEvent<WorkerReply>) => {
      if (signal.aborted || data.kind === 'engine') return;
      if (data.kind === 'progress') onProgress?.(data.update);
      else resolve(data);
    };
    worker.onmessageerror = () => reject(new Error('The browser could not read the worker result.'));
    worker.onerror = (event) => reject(new Error(event.message || 'The browser worker stopped.'));
    if (signal.aborted) abort();
    else worker.postMessage(request);
  }).finally(() => { worker.onmessage = worker.onmessageerror = worker.onerror = null; });
}

/**
 * Keeps one idle worker with the core engine compiled, so a quick tool does not
 * pay for a new worker and a 28 MB compile on every run. Runs that loaded other
 * engines or large files retire their worker instead, releasing its memory.
 */
class WorkerPool {
  private idle?: Worker;
  private engine?: WebAssembly.Module;
  constructor(private make: () => Worker) {}

  take() {
    const worker = this.idle ?? this.make();
    this.idle = undefined;
    return worker;
  }
  give(worker: Worker, reusable: boolean) {
    if (reusable && !this.idle) this.idle = worker;
    else worker.terminate();
  }
  get module() { return this.engine; }

  /** Compile the core engine in the idle worker while the user is choosing a tool. */
  warm(worker: Worker) {
    this.idle = worker;
    const save = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData;
    if (save || typeof WebAssembly !== 'object') return;
    worker.addEventListener('message', ({ data }: MessageEvent<WorkerReply>) => {
      if (data.kind === 'engine') this.engine ??= data.module;
    });
    worker.postMessage({ action: 'warm' } satisfies WorkerRequest);
  }
}

export class BrowserBackend implements Backend {
  readonly mode = 'browser';
  private files = new Map<string, StoredFile>();
  private folders = new Map<string, FileSystemDirectoryHandle>();
  private jobs = new Map<string, JobView>();
  private previews = new Map<string, string[]>();
  /** Outputs of explicit runs the user has not downloaded yet. */
  private unsaved = new Set<string>();
  private running = 0;
  private sequence = 0;

  private constructor(private tools: Map<string, ToolInfo>, private version: string, private workers: WorkerPool) {}

  static async open(makeWorker = newWorker) {
    const abort = new AbortController();
    const timer = setTimeout(() => abort.abort(new Error('The browser tool catalog timed out.')), 30000);
    const worker = makeWorker();
    try {
      const reply = await execute(worker, { action: 'catalog', folders: typeof directoryPicker() === 'function' }, abort.signal);
      if (reply.kind !== 'catalog') throw new Error(reply.kind === 'error' ? reply.error.message : 'Invalid browser catalog.');
      const workers = new WorkerPool(makeWorker);
      workers.warm(worker);
      return new BrowserBackend(new Map(reply.tools.map(tool => [tool.id, tool])), reply.version, workers);
    } catch (err) {
      worker.terminate();
      throw err;
    } finally {
      clearTimeout(timer);
    }
  }

  async getStatus(): Promise<Status> {
    return { instance_name: 'Dogubako Browser', version: this.version, mode: this.mode, auth: 'none' as const,
      setup_required: false, mcp_enabled: false, tools: this.tools.size, platform: 'browser', max_upload_mb: INPUT_LIMIT / MiB };
  }
  async getMe() { return null; }
  async listTools() { return Array.from(this.tools.values()); }
  async listCategories() { return null; }

  async pickPath(kind: 'file' | 'dir' | 'any') {
    const pick = directoryPicker();
    if (kind !== 'dir' || !pick) throw new Error('This browser cannot choose a folder.');
    try {
      const folder = await pick.call(globalThis, { mode: 'read' });
      return this.acceptFolder(folder);
    } catch (err) {
      if (err instanceof DOMException && err.name === 'AbortError') return null;
      throw err;
    }
  }

  acceptFolder(handle: FileSystemDirectoryHandle) {
    const ref = 'directory_' + crypto.randomUUID();
    this.folders.set(ref, handle);
    return ref;
  }

  pathLabel(ref: string) { return this.folders.get(ref)?.name; }

  private selectedFolders(tool: ToolInfo, params: Record<string, unknown>) {
    const selected = new Map<string, FileSystemDirectoryHandle>();
    for (const p of tool.params) {
      if (p.type !== 'path' || params[p.name] == null) continue;
      const folder = this.folders.get(String(params[p.name]));
      if (!folder || p.kind !== 'dir') throw Object.assign(new Error('Choose the folder again in this tab.'), { code: 'invalid_input', param: p.name });
      selected.set(p.name, folder);
    }
    return selected;
  }

  private checkSpace(bytes: number) {
    for (const { file } of this.files.values()) bytes += file.size;
    if (bytes > SESSION_LIMIT) throw new Error('This tab has reached its 512 MiB file limit. Remove files from Files and try again.');
  }

  private store(file: File, jobId?: string, track = false): FileRef {
    const ref = 'local_' + ++this.sequence;
    if (track) this.unsaved.add(ref);
    const mime = file.type || 'application/octet-stream';
    this.files.set(ref, { file, view: { id: ref, mime, name: file.name, size: file.size, created_at: now(), source: jobId ? 'artifact' : 'upload', job_id: jobId } });
    return { ref, name: file.name, size: file.size, mime };
  }
  async uploadFiles(files: File[], onProgress?: (fraction: number) => void, signal?: AbortSignal) {
    signal?.throwIfAborted();
    this.checkSpace(files.reduce((sum, file) => sum + file.size, 0));
    const refs = files.map(file => this.store(file));
    onProgress?.(1);
    return refs;
  }
  async describeFile(ref: string): Promise<FileRef> {
    const item = this.files.get(ref);
    if (!item) throw new Error('The file is no longer in this tab. Choose it again.');
    const { name, size, mime } = item.view;
    return { ref, name, size, mime };
  }
  private url(id?: string) {
    const item = id && this.files.get(id);
    return item ? (item.url ??= URL.createObjectURL(item.file)) : '';
  }
  fileUrl(ref: FileRef) { return this.url(ref.ref); }
  artifactUrl(a: Artifact) { return this.url(a.id); }
  downloadUrl(a: Artifact) { return this.url(a.id); }
  async downloadArtifact(a: Artifact) {
    const url = this.artifactUrl(a);
    if (!url) throw new Error('This file is no longer available.');
    triggerDownload(url, a.name);
    this.markSaved(a.id);
  }
  markSaved(id?: string) { if (id) this.unsaved.delete(id); }
  unsavedWork() { return { files: this.unsaved.size, running: this.running }; }
  async downloadArtifacts(artifacts: Artifact[]) {
    const { zipFiles } = await import('../browser/zip');
    const blob = await zipFiles(artifacts.map(a => {
      const source = a.id && this.files.get(a.id);
      if (!source) throw new Error('An output file is no longer in this tab.');
      return { file: source.file, path: a.rel_path || a.name };
    }));
    const url = URL.createObjectURL(blob);
    try { triggerDownload(url, 'dogubako-output.zip'); }
    finally { setTimeout(() => URL.revokeObjectURL(url), 60000); }
    for (const a of artifacts) this.markSaved(a.id);
  }
  async listFiles() {
    const files = Array.from(this.files.values(), item => item.view);
    return { files, used: files.reduce((sum, item) => sum + item.size, 0), quota: SESSION_LIMIT };
  }
  async deleteFile(id: string) {
    const stored = this.files.get(id);
    if (stored?.url) URL.revokeObjectURL(stored.url);
    this.files.delete(id);
    this.unsaved.delete(id);
    const job = stored?.view.job_id && this.jobs.get(stored.view.job_id);
    if (job && job.result) job.result.artifacts = job.result.artifacts.filter(a => a.id !== id);
  }

  private inputs(tool: ToolInfo, params: Record<string, unknown>) {
    const selected = new Map<string, File>();
    for (const p of tool.params) {
      if (p.type !== 'file' || params[p.name] == null) continue;
      const refs = Array.isArray(params[p.name]) ? params[p.name] as unknown[] : [params[p.name]];
      for (const ref of refs) {
        const source = typeof ref === 'string' && this.files.get(ref);
        if (!source) throw Object.assign(new Error('Choose the file again in this tab.'), { code: 'invalid_input', param: p.name });
        selected.set(source.view.id, source.file);
      }
    }
    let bytes = 0;
    for (const file of selected.values()) bytes += file.size;
    if (bytes > INPUT_LIMIT) throw new Error('The selected files exceed the browser limit of 128 MiB per run.');
    return selected;
  }

  private outputs(result: BrowserResult, job: JobView, ephemeral: boolean) {
    const outputs = (result.artifacts ?? []).map(a => ({ ...a, file: new File([a.blob], a.name, { type: a.blob.type }) }));
    if (ephemeral) {
      for (const id of this.previews.get(job.tool_id) ?? []) void this.deleteFile(id);
      this.previews.delete(job.tool_id);
    }
    this.checkSpace(outputs.reduce((sum, item) => sum + item.file.size, 0));
    const artifacts = outputs.map(({ file, label, rel_path }) => {
      const { ref, name, size, mime } = this.store(file, job.id, !ephemeral);
      return { id: ref, name, size, mime, label, rel_path };
    });
    if (ephemeral && artifacts.length) this.previews.set(job.tool_id, artifacts.map(a => a.id));
    return { ...result, artifacts, data: result.data ?? null };
  }

  run(toolId: string, params: Record<string, unknown>, opts: RunOptions = {}): RunHandle {
    const abort = new AbortController();
    const tool = this.tools.get(toolId);
    const start = performance.now();
    const publicParams = Object.fromEntries((tool?.params ?? []).filter(p => p.type !== 'secret' && Object.hasOwn(params, p.name)).map(p => [p.name, params[p.name]]));
    const base: JobView = { id: 'run_' + ++this.sequence, tool_id: toolId, status: 'running', created_at: now(), params: publicParams };
    const timeout = Math.max(1, tool?.timeout_secs || 60);
    const timer = setTimeout(() => abort.abort(Object.assign(new Error('The browser tool timed out.'), { code: 'timeout', seconds: timeout })), timeout * 1000);
    const done = (async () => {
      let job: JobView;
      this.running++;
      try {
        opts.onUpdate?.(base);
        if (!tool) throw new Error('This tool is unavailable in the browser edition.');
        const request: WorkerRequest = { action: 'run', toolId, params, files: this.inputs(tool, params),
          folders: this.selectedFolders(tool, params), engine: this.workers.module };
        const worker = this.workers.take();
        let reply: TerminalReply | undefined;
        try {
          reply = await execute(worker, request, abort.signal, update => opts.onUpdate?.({ ...base, ...update }));
        } finally {
          this.workers.give(worker, !abort.signal.aborted && reply?.kind !== 'catalog' && !!reply?.reusable);
        }
        abort.signal.throwIfAborted();
        if (reply.kind === 'error') throw reply.error;
        if (reply.kind !== 'result') throw new Error('Invalid worker result.');
        job = { ...base, status: 'succeeded', result: { ...this.outputs(reply.result, base, !!opts.ephemeral), duration_ms: Math.round(performance.now() - start) } };
      } catch (cause) {
        const err = cause as ToolErrorView;
        const error = { code: err?.code || 'failed', message: err?.message || String(cause), param: err?.param, seconds: err?.seconds, hint: err?.hint };
        job = { ...base, status: error.code === 'cancelled' ? 'cancelled' : 'failed', error };
      } finally {
        clearTimeout(timer);
        this.running--;
      }
      job.finished_at = now();
      if (!opts.ephemeral && readJson('dgb.prefs.history', true)) this.jobs.set(job.id, job);
      opts.onUpdate?.(job);
      return job;
    })();
    return { done, cancel: async () => abort.abort(Object.assign(new Error('Run cancelled.'), { code: 'cancelled' })) };
  }

  async listJobs(limit = 100) { return Array.from(this.jobs.values()).reverse().slice(0, limit); }
  async deleteJob(id: string) {
    this.jobs.delete(id);
    for (const [ref, item] of this.files) if (item.view.job_id === id) await this.deleteFile(ref);
  }
  async discardRun(id: string) { return this.deleteJob(id); }
  async deps() { return { dependencies: [], platform: 'browser' }; }
  async models() { return { models: [], downloads: [] }; }
  async modelDownload() { throw new Error('Model downloads require a Dogubako installation.'); }
  async modelRemove() { throw new Error('Model storage requires a Dogubako installation.'); }
  async assistantInfo() { return { enabled: false, private_network: false, server_provider: null }; }
  async assistantChat(): Promise<never> { throw new Error('The assistant requires a Dogubako installation.'); }
  async assistantModels(): Promise<never> { throw new Error('The assistant requires a Dogubako installation.'); }
}
