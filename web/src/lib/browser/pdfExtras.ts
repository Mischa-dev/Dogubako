import { Directory, File as WasiFile, type PreopenDirectory } from '@bjorn3/browser_wasi_shim';
import { fontUrls, start, wasmUrl } from 'virtual:dogubako-poppler';

const encoder = new TextEncoder();
const decoder = new TextDecoder();
type FileSystem = ReturnType<typeof start>['FS'];
const utilities = new Set(['pdfinfo', 'pdftoppm', 'pdftotext', 'pdffonts', 'pdfimages']);
const OUTPUT_LIMIT = 128 * 1024 * 1024;

async function loadAsset(url: string): Promise<ArrayBuffer> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Could not load a Poppler asset (HTTP ${response.status})`);
  return response.arrayBuffer();
}

/** Accumulate bytes, retaining exact whitespace and UTF-8 split across C writes. */
class BufferWriter {
  private buffer: Uint8Array<ArrayBuffer> = new Uint8Array(4096);
  private used = 0;

  write = (byte: number) => {
    if (this.used === this.buffer.length) {
      if (this.used >= OUTPUT_LIMIT) throw new Error('PDF output is too large for this tab.');
      const larger = new Uint8Array(this.used * 2);
      larger.set(this.buffer);
      this.buffer = larger;
    }
    this.buffer[this.used++] = byte;
  };

  bytes() { return this.buffer.subarray(0, this.used); }
}

function copyOutput(fs: FileSystem, tmp: Directory, prefix: string): void {
  // Native tools use temp_dir("images") or temp_dir("rN") and a fixed output prefix.
  const match = /^\/tmp\/([^/]+)\/([^/]+)$/.exec(prefix);
  if (!match) throw new Error('Unexpected PDF output directory');
  const dir = tmp.contents.get(match[1]);
  if (!(dir instanceof Directory)) throw new Error('Missing PDF output directory');
  const names = fs.readdir('/tmp/' + match[1]).filter(name => name.startsWith(match[2]));
  if (names.length > 2000) throw new Error('Too many images. Select a smaller page range.');
  let bytes = 0;
  for (const name of names) {
    const data = fs.readFile('/tmp/' + match[1] + '/' + name);
    bytes += data.length;
    if (bytes > OUTPUT_LIMIT) throw new Error('PDF outputs exceed 128 MiB. Select fewer pages or lower the DPI.');
    dir.contents.set(name, new WasiFile(data));
  }
}

async function inspectEncryption(inputs: Directory) {
  const file = inputs.contents.values().next().value;
  if (!(file instanceof WasiFile)) throw new Error('Choose a PDF file.');
  const { createQpdf } = await import('@mssio/qpdf-wasm');
  const qpdf = await createQpdf({ inline: true });
  try {
    return await qpdf.run(['--show-encryption', 'input.pdf'], { files: { 'input.pdf': file.data } });
  } finally {
    qpdf.terminate();
  }
}

export async function preparePoppler(
  id: string, input: PreopenDirectory, _output: PreopenDirectory, tmp: PreopenDirectory, job: PreopenDirectory,
): Promise<() => number> {
  const fontsNeeded = id === 'pdf.to_images';
  const [compiled, fonts, encryption] = await Promise.all([
    loadAsset(wasmUrl).then(bytes => WebAssembly.compile(bytes)),
    fontsNeeded ? Promise.all(Object.entries(fontUrls).map(async ([name, url]) =>
      [name, new Uint8Array(await loadAsset(url))] as const)) : [],
    id === 'pdf.info' ? inspectEncryption(input.dir) : undefined,
  ]);

  return () => {
    try {
      const request = job.dir.contents.get('poppler.json');
      if (!(request instanceof WasiFile)) throw new Error('PDF command is missing');
      const { program, args } = JSON.parse(decoder.decode(request.data)) as { program: string; args: string[] };
      if (program === 'qpdf' && encryption && args[0] === '--show-encryption') {
        job.dir.contents.set('poppler.stdout', new WasiFile(encoder.encode(encryption.stdout)));
        job.dir.contents.set('poppler.stderr', new WasiFile(encoder.encode(encryption.stderr)));
        return encryption.exitCode;
      }
      if (!utilities.has(program)) throw new Error('Unknown PDF utility');

      const stdout = new BufferWriter();
      const stderr = new BufferWriter();
      const engine = start({
        thisProgram: program, noExitRuntime: false, stdout: stdout.write, stderr: stderr.write,
        instantiateWasm: (imports, ready) => {
          const instance = new WebAssembly.Instance(compiled, imports);
          ready(instance, compiled);
          return instance.exports;
        },
      });
      engine.FS.mkdir('/input');
      for (const arg of args.filter(a => a.startsWith('/input/'))) {
        const file = input.dir.contents.get(arg.slice('/input/'.length));
        if (!(file instanceof WasiFile)) throw new Error('PDF input is missing');
        engine.FS.writeFile(arg, file.data, { canOwn: true });
      }
      if (program === 'pdftoppm') {
        engine.FS.mkdir('/fonts');
        for (const [name, data] of fonts) engine.FS.writeFile('/fonts/' + name, data, { canOwn: true });
      }
      const outputPath = args.find(a => a.startsWith('/tmp/'));
      if (outputPath) {
        const match = /^\/tmp\/([^/]+)\/[^/]+$/.exec(outputPath);
        if (!match || !tmp.dir.contents.has(match[1])) throw new Error('Unknown PDF output directory');
        engine.FS.mkdir('/tmp/' + match[1]);
      }
      const status = engine.callMain([...args]);
      const message = decoder.decode(stderr.bytes());
      // This Poppler distribution includes the standard fonts but no external CMap data.
      const needsCMap = /unknown character collection|couldn.t find.*CMap/i.test(message);
      const missingFont = /couldn.t find.*CID font|no display font for/i.test(message);
      if ((program === 'pdftotext' && needsCMap) || (program === 'pdftoppm' && (needsCMap || missingFont))) {
        throw new Error('This PDF needs a font or character map absent from the browser edition.');
      }
      if (status === 0 && outputPath) copyOutput(engine.FS, tmp.dir, outputPath);
      job.dir.contents.set('poppler.stdout', new WasiFile(stdout.bytes()));
      job.dir.contents.set('poppler.stderr', new WasiFile(stderr.bytes()));
      return status;
    } catch (error) {
      job.dir.contents.set('poppler.stdout', new WasiFile([]));
      job.dir.contents.set('poppler.stderr', new WasiFile(encoder.encode(error instanceof Error ? error.message : String(error))));
      return 1;
    }
  };
}
