import createCore, { type CoreFS, type MediaCore } from '@ffmpeg/core';
import wasmUrl from '@ffmpeg/core/wasm?url';
import { Directory, File as WasiFile, type PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import { fetchAsset } from './fetchAsset';

interface Mounts {
  job: PreopenDirectory;
  input: PreopenDirectory;
  output: PreopenDirectory;
  tmp: PreopenDirectory;
}

interface Command {
  program: 'ffmpeg' | 'ffprobe';
  args: string[];
  cwd: string;
  timeout_ms: number;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

function entries(fs: CoreFS, path: string) {
  return fs.readdir(path).filter(name => name !== '.' && name !== '..');
}

// Each invocation starts with the current Rust job files. Rust can rename
// or remove files between commands, so clear any stale entries too.
function syncToMedia(fs: CoreFS, path: string, dir: Directory) {
  const existing = new Set(entries(fs, path));
  for (const [name, node] of dir.contents) {
    const child = path + '/' + name;
    if (node instanceof Directory) {
      if (!existing.has(name)) fs.mkdir(child);
      syncToMedia(fs, child, node);
    } else if (node instanceof WasiFile) {
      fs.writeFile(child, node.data, { canOwn: true });
    }
    existing.delete(name);
  }
  for (const name of existing) {
    const child = path + '/' + name;
    if (fs.isDir(fs.stat(child).mode)) {
      syncToMedia(fs, child, new Directory([]));
      fs.rmdir(child);
    } else fs.unlink(child);
  }
}

function syncToRust(fs: CoreFS, path: string, dir: Directory) {
  const names = new Set(entries(fs, path));
  for (const name of dir.contents.keys()) {
    if (!names.has(name)) dir.contents.delete(name);
  }
  for (const name of names) {
    const child = path + '/' + name;
    if (fs.isDir(fs.stat(child).mode)) {
      const node = dir.contents.get(name);
      const folder = node instanceof Directory ? node : new Directory([]);
      dir.contents.set(name, folder);
      syncToRust(fs, child, folder);
    } else {
      dir.contents.set(name, new WasiFile(fs.readFile(child)));
    }
  }
}

/** Half of what is kept of each output stream. */
const LOG_HALF = 1024 * 1024;

/**
 * Program output, bounded to its first and last part. Tools read setup lines
 * at the top and results at the end (the last frame, a summary), so a long log
 * loses whole lines from the middle.
 */
export function boundedLog(half = LOG_HALF) {
  let head = '';
  let tail = '';
  return {
    add(line: string) {
      if (!tail && head.length + line.length < half) { head += line + '\n'; return; }
      tail += line + '\n';
      if (tail.length > 2 * half) tail = tail.slice(tail.indexOf('\n', tail.length - half) + 1);
    },
    text: () => head + tail,
  };
}

/** FFmpeg input options apply per input, including nested playlists. All
 * command-line arguments originate from Rust's media handlers. The allowlist
 * also constrains URLs read from a user-supplied manifest inside the codec. */
function localInputArgs(args: string[]) {
  return args.flatMap(arg => arg === '-i' ? ['-protocol_whitelist', 'file,pipe', '-i'] : [arg]);
}

/** Each job receives a new FFmpeg VM. Only /input, /output and /tmp contain
 * job data. /job (request parameters, replies) is never mounted in the codec. */
export function mediaCommand(core: MediaCore, mounts: Mounts) {
  const fs = core.FS;
  for (const path of ['/input', '/output', '/bridge']) fs.mkdir(path);
  syncToMedia(fs, '/input', mounts.input.dir);
  return () => {
    let code = 1;
    let stdout = new Uint8Array();
    const logs = { stdout: boundedLog(), stderr: boundedLog() };
    core.setLogger(({ type, message }) => {
      // The upstream CLI prints Aborted() on ordinary successful exits.
      if (message !== 'Aborted()') logs[type].add(message);
    });
    try {
      const request = mounts.job.dir.contents.get('media.json');
      if (!(request instanceof WasiFile)) throw new Error('Missing browser media request.');
      const cmd: Command = JSON.parse(decoder.decode(request.data));
      syncToMedia(fs, '/tmp', mounts.tmp.dir);
      syncToMedia(fs, '/output', mounts.output.dir);
      fs.chdir(cmd.cwd);
      core.reset();
      core.setTimeout(cmd.timeout_ms);
      const args = localInputArgs(cmd.args);
      if (cmd.program === 'ffprobe') {
        // ffprobe in core 0.12.10 leaves ret at -1 even on success. Its JSON
        // format exposes errors explicitly; stale replies must not survive.
        const path = '/bridge/probe.json';
        fs.writeFile(path, new Uint8Array());
        core.ffprobe(...args, '-show_error', '-o', path);
        stdout = new Uint8Array(fs.readFile(path));
        const probe = JSON.parse(decoder.decode(stdout));
        code = probe.format && !probe.error ? 0 : 1;
      } else if (cmd.program === 'ffmpeg') {
        // Do not pass binary PCM through Emscripten's text stdout callback.
        const binary = args.at(-1) === 'pipe:1';
        if (binary) args[args.length - 1] = '/bridge/stdout';
        code = core.exec(...args);
        if (binary && code === 0) {
          stdout = new Uint8Array(fs.readFile('/bridge/stdout'));
          fs.unlink('/bridge/stdout');
        } else stdout = encoder.encode(logs.stdout.text());
        if (code === 0) {
          syncToRust(fs, '/tmp', mounts.tmp.dir);
          syncToRust(fs, '/output', mounts.output.dir);
        }
      } else throw new Error('Unknown browser media program.');
    } catch (err) {
      code = 1;
      logs.stderr.add(String(err));
    }
    mounts.job.dir.contents.set('media.stdout', new WasiFile(stdout));
    mounts.job.dir.contents.set('media.stderr', new WasiFile(encoder.encode(logs.stderr.text())));
    return code;
  };
}

export async function loadMediaCommand(mounts: Mounts) {
  return mediaCommand(await createCore({ wasmBinary: await fetchAsset(wasmUrl, 'media engine') }), mounts);
}
