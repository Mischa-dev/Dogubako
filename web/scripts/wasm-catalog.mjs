// Run the built guest itself so the UI only advertises tools linked into it.
import { readFile, writeFile } from 'node:fs/promises';
import { checkWasmCatalog } from './check-wasm-catalog.mjs';
import { File, OpenFile, PreopenDirectory, WASI } from '@bjorn3/browser_wasi_shim';

const assets = new URL('../src/lib/browser/assets/', import.meta.url);
const job = new PreopenDirectory('/job', new Map());
const stdio = () => new OpenFile(new File([]));
const wasi = new WASI(['dogubako', 'catalog'], [], [stdio(), stdio(), stdio(), job], { debug: false });
const { instance } = await WebAssembly.instantiate(await readFile(new URL('dogubako.wasm', assets)), {
  wasi_snapshot_preview1: wasi.wasiImport,
  dogubako: {
    report_progress() {},
    run_ocr() { throw new Error('Unexpected OCR during catalog generation'); },
    run_image() { throw new Error('Unexpected image conversion during catalog generation'); },
    run_media() { throw new Error('Unexpected FFmpeg command during catalog generation'); },
    run_poppler() { throw new Error('Unexpected PDF command during catalog generation'); },
  },
});
if (wasi.start(instance) !== 0) throw new Error('WASM could not enumerate its tool registry');
const reply = JSON.parse(new TextDecoder().decode(job.dir.contents.get('result.json').data));
if (reply.error) throw new Error(reply.message);
const native = JSON.parse(await readFile(new URL('../../site/public/tools.json', import.meta.url), 'utf8'));
checkWasmCatalog(reply.output, native.tools);
const entries = reply.output.sort((a, b) => a.id.localeCompare(b.id)).map(spec => {
  const fields = spec.params.filter(p => p.type === 'file').map(p => p.name);
  return '  ' + JSON.stringify(spec.id) + ': ' + JSON.stringify(fields);
});
await writeFile(new URL('wasm-tools.json', assets), '{\n' + entries.join(',\n') + '\n}\n');
console.log('Browser Rust engine contains ' + entries.length + ' tools.');
