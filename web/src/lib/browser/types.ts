export interface BrowserProgress { progress?: number; message?: string }

/** Local tools run in a dedicated worker. Only files referenced by the input schema are available. */
export interface BrowserContext {
  file(ref: unknown): File;
  onProgress?(update: BrowserProgress): void;
  folders?: ReadonlyMap<string, FileSystemDirectoryHandle>;
}

export interface BrowserArtifact {
  name: string;
  blob: Blob;
  label?: string;
  rel_path?: string;
}

export interface BrowserResult {
  text?: string;
  text_mime?: string;
  data?: unknown;
  artifacts?: BrowserArtifact[];
  warnings?: string[];
}

export type BrowserHandler = (params: Record<string, unknown>, ctx: BrowserContext) => BrowserResult | Promise<BrowserResult>;
export type BrowserHandlers = Record<string, BrowserHandler>;

export function invalid(param: string, message: string): never {
  throw Object.assign(new Error(message), { code: 'invalid_input', param });
}
