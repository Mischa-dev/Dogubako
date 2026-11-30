import { Directory, File as WasiFile, PreopenDirectory } from '@bjorn3/browser_wasi_shim';

/** Real folder handles and file metadata stay inside this tab and its worker. */
export type DirectoryPicker = (opts: { mode: 'read' }) => Promise<FileSystemDirectoryHandle>;
export function directoryPicker(): DirectoryPicker | undefined {
  return (globalThis as typeof globalThis & { showDirectoryPicker?: DirectoryPicker }).showDirectoryPicker;
}

interface ReadableDirectory extends FileSystemDirectoryHandle {
  values(): AsyncIterableIterator<FileSystemFileHandle | FileSystemDirectoryHandle>;
}

function safeName(name: string) {
  if (!name || name === '.' || name === '..' || name.includes('/') || name.includes('\0')) {
    throw new Error('The browser returned an invalid folder entry name.');
  }
  return name;
}

export class SelectedFile extends WasiFile {
  constructor(bytes: ArrayBuffer, private mtime: number) { super(bytes, { readonly: true }); }
  override stat() {
    const stat = super.stat();
    // A WASI Preview 1 timestamp is an unsigned 64-bit count of nanoseconds.
    const nanos = BigInt(Math.max(0, Math.trunc(this.mtime))) * 1_000_000n;
    stat.mtim = nanos > 0xffff_ffff_ffff_ffffn ? 0xffff_ffff_ffff_ffffn : nanos;
    const write = stat.write_bytes.bind(stat);
    stat.write_bytes = (view, ptr) => {
      write(view, ptr);
      // In browser_wasi_shim 0.4.2 the last three fields overlap and are
      // misaligned. Rust's preview1 libc expects four consecutive u64s here.
      view.setBigUint64(ptr + 32, stat.size, true);
      view.setBigUint64(ptr + 40, stat.atim, true);
      view.setBigUint64(ptr + 48, stat.mtim, true);
      view.setBigUint64(ptr + 56, stat.ctim, true);
    };
    return stat;
  }
}

export async function mountFolders(
  selected: ReadonlyMap<string, FileSystemDirectoryHandle>, inputBytes: number,
) {
  const mounted = new Directory([]);
  const paths: Record<string, string> = Object.create(null);
  const pending: { target: Directory; source: File; name: string }[] = [];
  let bytes = inputBytes;
  let entries = 0;

  async function scan(dir: FileSystemDirectoryHandle, target: Directory): Promise<void> {
    for await (const child of (dir as ReadableDirectory).values()) {
      const name = safeName(child.name);
      if (++entries > 4096) throw Object.assign(new Error('Choose smaller folders (4,096 entries per run).'), { code: 'limit_exceeded' });
      if (child.kind === 'directory') {
        const nested = new Directory([]);
        target.contents.set(name, nested); // Empty directories are significant.
        await scan(child as FileSystemDirectoryHandle, nested);
      } else {
        const source = await (child as FileSystemFileHandle).getFile();
        bytes += source.size;
        if (bytes > 128 * 1024 * 1024) throw Object.assign(new Error('The selected folders exceed 128 MiB per run.'), { code: 'limit_exceeded' });
        pending.push({ target, source, name });
      }
    }
  }

  // Decide if the full snapshot fits before reading any file contents.
  for (const [param, handle] of selected) {
    const slot = String(mounted.contents.size);
    const rootName = safeName(handle.name || 'folder');
    const root = new Directory([]);
    mounted.contents.set(slot, new Directory([[rootName, root]]));
    paths[param] = '/folders/' + slot + '/' + rootName;
    await scan(handle, root);
  }
  for (const { target, source, name } of pending) {
    target.contents.set(name, new SelectedFile(await source.arrayBuffer(), source.lastModified));
  }
  return { mount: new PreopenDirectory('/folders', mounted.contents), paths };
}
