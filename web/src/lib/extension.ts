/**
 * The browser extension ships this edition as an extension page. Its background script
 * fetches what someone right-clicked, leaves it in IndexedDB under an id, and opens
 * (or messages) this page with that id. Nothing here runs outside the extension.
 * The shared record shape is in apps/browser-extension/src/handoff.js.
 */
import type { Backend } from './backend';
import type { ToolInfo } from './types';

export const HANDOFF_DB = 'dogubako-extension';
export const HANDOFF_STORE = 'handoff';
export const HANDOFF_MESSAGE = 'dogubako:handoff';

export interface HandoffFile { name: string; type: string; blob: Blob }
export interface Handoff {
  files: HandoffFile[];
  /** Open this tool with the files instead of the drop screen. */
  tool?: string;
  params?: Record<string, unknown>;
  /** The source could not be read; say why and where it came from. */
  error?: string;
  source?: string;
}

interface ExtensionRuntime {
  id?: string;
  onMessage?: { addListener(fn: (msg: unknown, sender: unknown, reply: (r: unknown) => void) => boolean | void): void };
}
interface ExtensionTabs { getCurrent(): Promise<{ id?: number } | undefined> }

function api(): { runtime?: ExtensionRuntime; tabs?: ExtensionTabs } | undefined {
  const g = globalThis as { chrome?: { runtime?: ExtensionRuntime; tabs?: ExtensionTabs }; browser?: { runtime?: ExtensionRuntime; tabs?: ExtensionTabs } };
  return g.browser?.runtime?.id ? g.browser : g.chrome?.runtime?.id ? g.chrome : undefined;
}

/** True on an extension page (chrome-extension:// or moz-extension://) with the extension API present. */
export function isExtension(): boolean {
  return typeof location !== 'undefined' && /^(chrome|moz|safari-web)-extension:$/.test(location.protocol) && !!api();
}

function openDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(HANDOFF_DB, 1);
    req.onupgradeneeded = () => { if (!req.result.objectStoreNames.contains(HANDOFF_STORE)) req.result.createObjectStore(HANDOFF_STORE); };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  });
}

/** Read and delete in one transaction, so two open tabs can never both take the same handoff. */
export async function takeHandoff(id: string): Promise<Handoff | undefined> {
  const db = await openDb();
  try {
    return await new Promise<Handoff | undefined>((resolve, reject) => {
      const tx = db.transaction(HANDOFF_STORE, 'readwrite');
      const store = tx.objectStore(HANDOFF_STORE);
      let value: Handoff | undefined;
      const get = store.get(id);
      get.onsuccess = () => { value = get.result as Handoff | undefined; if (value) store.delete(id); };
      tx.oncomplete = () => resolve(value);
      tx.onerror = () => reject(tx.error);
      tx.onabort = () => reject(tx.error);
    });
  } finally {
    db.close();
  }
}

export interface HandoffTarget {
  backend: Backend;
  toolMap: Map<string, ToolInfo>;
  /** Show the drop screen for these files. */
  openFiles(refs: Awaited<ReturnType<Backend['uploadFiles']>>): void;
  /** Open a tool with these files and settings. */
  openTool(toolId: string, refs: Awaited<ReturnType<Backend['uploadFiles']>>, params?: Record<string, unknown>): void;
  notify(text: string, tone: 'info' | 'error'): void;
}

export async function applyHandoff(h: Handoff, t: HandoffTarget): Promise<void> {
  if (h.error) {
    t.notify(`${h.error}${h.source ? ` (${h.source})` : ''}`, 'error');
    return;
  }
  const files = h.files.map((f) => new File([f.blob], f.name, { type: f.type || f.blob.type }));
  if (!files.length) return;
  const refs = await t.backend.uploadFiles(files);
  if (h.tool && t.toolMap.has(h.tool)) t.openTool(h.tool, refs, h.params);
  else t.openFiles(refs);
}

const seen = new Set<string>();

async function handle(id: string, t: HandoffTarget): Promise<boolean> {
  if (seen.has(id)) return false;
  seen.add(id);
  const h = await takeHandoff(id);
  if (!h) return false;
  await applyHandoff(h, t).catch((e) => t.notify(e instanceof Error ? e.message : String(e), 'error'));
  return true;
}

/**
 * Take the handoff named in this page's address (a fresh tab), and listen for later ones
 * addressed to this tab (the background script reuses an open Dogubako tab). Returns a cleanup.
 */
export function listenForHandoffs(t: HandoffTarget): () => void {
  const ext = api();
  if (!ext || !isExtension()) return () => {};
  let live = true;
  const params = new URLSearchParams(location.search);
  const first = params.get('handoff');
  if (first) {
    params.delete('handoff');
    const qs = params.toString();
    history.replaceState(history.state, '', `${location.pathname}${qs ? `?${qs}` : ''}${location.hash}`);
    void handle(first, t);
  }
  // Known before the first message can arrive: the background script only messages a tab it saw open.
  let myTab: number | undefined;
  void ext.tabs?.getCurrent().then((tab) => { myTab = tab?.id; }).catch(() => {});
  ext.runtime?.onMessage?.addListener((msg, _sender, reply) => {
    const m = msg as { type?: string; id?: string; tab?: number } | null;
    if (!live || m?.type !== HANDOFF_MESSAGE || typeof m.id !== 'string' || myTab === undefined || m.tab !== myTab) return;
    void handle(m.id, t).then((taken) => reply({ taken }), () => reply({ taken: false }));
    return true;
  });
  return () => { live = false; };
}
