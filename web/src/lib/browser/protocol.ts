import type { ToolErrorView, ToolInfo } from '../types';
import type { BrowserProgress, BrowserResult } from './types';

/** `engine` is the compiled core module, shared so a new worker skips compilation. */
export type WorkerRequest = { action: 'catalog'; folders?: boolean } | { action: 'warm' } | {
  action: 'run';
  toolId: string;
  params: Record<string, unknown>;
  files: Map<string, File>;
  folders?: Map<string, FileSystemDirectoryHandle>;
  engine?: WebAssembly.Module;
};

export type WorkerReply =
  | { kind: 'catalog'; version: string; tools: ToolInfo[] }
  | { kind: 'progress'; update: BrowserProgress }
  | { kind: 'engine'; module: WebAssembly.Module }
  /** `reusable`: the run loaded only the core engine, so the worker holds no large state. */
  | { kind: 'result'; result: BrowserResult; reusable?: boolean }
  | { kind: 'error'; error: ToolErrorView; reusable?: boolean };
