// @vitest-environment node
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { textHandlers } from '../lib/browser/text';
import type { BrowserArtifact } from '../lib/browser/types';

const asset = resolve('src/lib/browser/assets/dogubako.wasm');
const sample = new File(['abc'], 'example.txt', { lastModified: Date.UTC(2024, 5, 7, 8, 9, 10) });
const contents = new Map<string, File>([['a', sample], ['b', new File(['abc'], 'copy.txt')], ['c', new File(['ac'], 'changed.txt')]]);
function run(id: string, params: Record<string, unknown>, extra: Record<string, File> = {}) {
  return textHandlers['files.' + id](params, { file(ref) {
    const file = extra[String(ref)] ?? contents.get(String(ref));
    if (!file) throw new Error('Unexpected input ' + ref);
    return file;
  } });
}
const reopen = (a: BrowserArtifact) => new File([a.blob], a.name, { type: a.blob.type });

describe.skipIf(!existsSync(asset))('Rust browser file tools', () => {
  beforeAll(() => {
    const wasm = readFileSync(asset);
    vi.stubGlobal('fetch', async (url: string) => {
      if (!url.includes('dogubako.wasm')) throw new Error('Unexpected network request: ' + url);
      return new Response(wasm, { headers: { 'Content-Type': 'application/wasm' } });
    });
  });
  afterAll(() => vi.unstubAllGlobals());

  it('hashes and verifies bytes with the eight native algorithms', async () => {
    const algorithms = ['md5', 'sha1', 'sha256', 'sha512', 'sha3-256', 'blake3', 'crc32', 'xxh3'];
    const { data } = await run('hash', { input: ['a'], algorithms, uppercase: true });
    const hashes = (data as { results: { hashes: Record<string, string> }[] }).results[0].hashes;
    expect(Object.keys(hashes).sort()).toEqual(algorithms.sort());
    expect(hashes.sha256).toBe('BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD');
    for (const [algo, digest] of Object.entries(hashes)) {
      const { data: verification } = await run('hash', { input: ['a'], checksums: `${algo} (example.txt) = ${digest}` });
      expect(verification).toMatchObject({ all_ok: true, ok: 1 });
    }
  });
  it('compares bytes and lines, groups equal uploaded files and inspects their contents', async () => {
    expect((await run('compare', { left: 'a', right: 'c' })).data).toMatchObject({ identical: false, first_difference: { offset: 1 }, lines_removed: 1 });
    expect((await run('duplicates_uploaded', { input: ['b', 'c', 'a'] })).data).toMatchObject({ groups: 1, duplicate_files: 1, wasted_space: 3 });
    expect((await run('type_detect', { input: ['a'] })).data).toMatchObject({ files: [{ mime: 'text/plain', size: 3, extension: 'txt' }] });
    expect((await run('hexdump', { input: 'a', offset: 1, length: 2, width: '8' })).text).toMatch(/00000001  62 63 .*\|bc\|/);
    expect((await run('mime_types', { query: '.png' })).data).toMatchObject({ table: { rows: [['.png', 'image/png']] } });
    const archive = '!<arch>\n' + 'hello.txt/'.padEnd(16) + '0'.padEnd(12) + '0'.padEnd(6) + '0'.padEnd(6) + '100644'.padEnd(8) + '2'.padEnd(10) + '`\nhi';
    expect((await run('binary_info', { input: 'ar' }, { ar: new File([archive], 'lib.a') })).data).toMatchObject({ format: 'Unix ar archive (static library)', members: 1 });
  });
  it('analyzes selected directory trees and preserves real file modification times', async () => {
    const lastModified = Date.UTC(2024, 0, 2);
    function file(name: string, text: string) {
      return { kind: 'file', name, getFile: async () => new File([text], name, { lastModified }) };
    }
    function directory(name: string, children: unknown[]): FileSystemDirectoryHandle {
      return { kind: 'directory', name, async *values() { yield* children; } } as unknown as FileSystemDirectoryHandle;
    }
    const root = directory('Examples', [file('a.txt', 'abc'), file('empty.txt', ''), directory('inner', [file('copy.txt', 'abc')]), directory('empty', [])]);
    const ctx = { folders: new Map([['path', root]]), file(): never { throw new Error('Unexpected unscoped file'); } };
    const folder = (id: string, params = {}) => textHandlers['files.' + id](params, ctx);
    expect((await folder('dir_size')).data).toMatchObject({ files: 3, folders: 2, total_size: 6 });
    expect((await folder('large_files', { min_size_mb: 0 })).data).toMatchObject({ matching_files: 3 });
    expect((await folder('duplicates', { min_size_kb: 0 })).data).toMatchObject({ duplicate_files: 1, wasted_space: 3 });
    expect((await folder('empty')).data).toMatchObject({ empty_files: 1, empty_folders: 1 });
    expect((await folder('search', { content: 'abc' })).data).toMatchObject({ table: { rows: expect.arrayContaining([['a.txt', 1, 'abc'], ['inner/copy.txt', 1, 'abc']]) } });
    const manifest = (await folder('manifest', { format: 'json', include_dirs: true })).artifacts![0];
    expect(manifest.name).toBe('Examples-manifest.json');
    const records = JSON.parse(await manifest.blob.text()).files;
    expect(records).toEqual(expect.arrayContaining([
      expect.objectContaining({ path: 'a.txt', modified: '2024-01-02T00:00:00Z' }),
      expect.objectContaining({ path: 'empty', modified: '' }),
    ]));
    const sums = (await folder('checksum_manifest')).artifacts!.find(a => a.name === 'SHA256SUMS')!;
    expect(await sums.blob.text()).toContain('  inner/copy.txt');
    const right = directory('Changed', [file('a.txt', 'abd'), file('empty.txt', ''), directory('empty', [])]);
    const diff = await textHandlers['files.compare_dirs']({}, { ...ctx, folders: new Map([['left', root], ['right', right]]) });
    expect(diff.data).toMatchObject({ different: 1, only_in_first: 2, identical: 1 });
  });
  it.each(['gzip', 'bzip2', 'xz', 'zstd', 'brotli'])('round-trips %s streams', async format => {
    const [compressed] = (await run('archive_create', { input: ['a'], format, level: 1 })).artifacts!;
    const [restored] = (await run('archive_extract', { input: ['packed'] }, { packed: reopen(compressed) })).artifacts!;
    expect(restored.name).toBe(sample.name);
    expect(await restored.blob.text()).toBe('abc');
  });
  it.each(['zip', '7z', 'tar', 'tar.gz', 'tar.bz2', 'tar.xz', 'tar.zst'])('creates, lists and extracts %s archives', async format => {
    const [packed] = (await run('archive_create', { input: ['a', 'b'], format, level: 1 })).artifacts!;
    const selected = { archive: reopen(packed) };
    const listing = (await run('archive_extract', { input: 'archive', list_only: true }, selected)).data;
    const modified = format === 'zip' ? '2024-06-07 08:09:10' : '2024-06-07T08:09:10Z';
    expect(listing).toMatchObject({ files: 2, total_size: 6 });
    const row = (listing as { table: { rows: unknown[][] } }).table.rows.find(([name]) => name === sample.name);
    expect(row?.[4]).toBe(modified);
    const { artifacts } = await run('archive_extract', { input: 'archive', output: 'files' }, selected);
    expect(artifacts!.map(a => a.name)).toEqual(['example.txt', 'copy.txt']);
    expect(await artifacts![1].blob.text()).toBe('abc');
  });
  it.each(['zip', '7z'])('decrypts password-protected %s and rejects a wrong password', async format => {
    const password = 'local test password';
    const [packed] = (await run('archive_create', { input: ['a'], format, level: 1, password })).artifacts!;
    const selected = { archive: reopen(packed) };
    if (format === '7z') {
      await expect(run('archive_extract', { input: 'archive', list_only: true }, selected)).rejects.toThrow();
      expect((await run('archive_extract', { input: 'archive', list_only: true, password }, selected)).data).toMatchObject({ files: 1 });
    }
    await expect(run('archive_extract', { input: 'archive', password: 'incorrect' }, selected)).rejects.toThrow();
    const { artifacts } = await run('archive_extract', { input: 'archive', password }, selected);
    expect(await artifacts![0].blob.text()).toBe('abc');
  });
  it('extracts a 7z fixture produced by libarchive', async () => {
    const packed = Buffer.from('N3q8ryccAANJ/KxeEQAAAAAAAABUAAAAAAAAAJuI7MQAKhvs2GI5FbGDUf//7YeAAAEEBgABCREABwsBAAEjAwEBBV0AAIAADAcACAoBWpYuLgAABQERIwBuAGUAcwB0AGUAZAAvAGkAbgBwAHUAdAAuAHQAeAB0AAAAFQYBACCApIEAAA==', 'base64');
    const { artifacts } = await run('archive_extract', { input: 'archive' }, { archive: new File([packed], 'fixture.7z') });
    expect(artifacts![0].rel_path).toBe('nested/input.txt');
    expect(await artifacts![0].blob.text()).toBe('Toolbox');
  });
  it('preserves duplicate basenames in distinct folders when repacking an external ZIP', async () => {
    // Plain ZIP fixture containing first/hello.txt and second/hello.txt, created by Python zipfile.
    const packed = Buffer.from('UEsDBBQAAAAAAAAAIQDxhmx6AwAAAAMAAAAPAAAAZmlyc3QvaGVsbG8udHh0b25lUEsDBBQAAAAAAAAAIQBmisoRAwAAAAMAAAAQAAAAc2Vjb25kL2hlbGxvLnR4dHR3b1BLAQIUAxQAAAAAAAAAIQDxhmx6AwAAAAMAAAAPAAAAAAAAAAAAAACAAQAAAABmaXJzdC9oZWxsby50eHRQSwECFAMUAAAAAAAAACEAZorKEQMAAAADAAAAEAAAAAAAAAAAAAAAgAEwAAAAc2Vjb25kL2hlbGxvLnR4dFBLBQYAAAAAAgACAHsAAABhAAAAAAA=', 'base64');
    const [rebuilt] = (await run('archive_extract', { input: 'archive', output: 'zip' }, { archive: new File([packed], 'folders.zip') })).artifacts!;
    const { artifacts } = await run('archive_extract', { input: 'archive', output: 'files' }, { archive: reopen(rebuilt) });
    expect(artifacts!.map(a => a.rel_path)).toEqual(['first/hello.txt', 'second/hello.txt']);
    expect(await Promise.all(artifacts!.map(a => a.blob.text()))).toEqual(['one', 'two']);
  });
});
