import type { ToolErrorView, ToolInfo } from '../types';
import type { BrowserProgress, BrowserResult } from './types';

export type WorkerRequest = { action: 'catalog'; folders?: boolean } | {
  action: 'run';
  toolId: string;
  params: Record<string, unknown>;
  files: Map<string, File>;
  folders?: Map<string, FileSystemDirectoryHandle>;
};

export type WorkerReply =
  | { kind: 'catalog'; version: string; tools: ToolInfo[] }
  | { kind: 'progress'; update: BrowserProgress }
  | { kind: 'result'; result: BrowserResult }
  | { kind: 'error'; error: ToolErrorView };
