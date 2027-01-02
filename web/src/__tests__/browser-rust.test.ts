// @vitest-environment node
import { retiredTool } from '../lib/toolAliases';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { textHandlers } from '../lib/browser/text';

const asset = resolve('src/lib/browser/assets/dogubako.wasm');
const noFiles = { file(): never { throw new Error('Unexpected file access'); } };

// Native-only frontend jobs omit the Rust artifact. The standalone CI job builds it first.
describe.skipIf(!existsSync(asset))('the shipped Rust WebAssembly module', () => {
  beforeAll(() => {
    const bytes = readFileSync(asset);
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (!url.includes('dogubako.wasm')) throw new Error('Unexpected network request: ' + url);
      return new Response(bytes, { headers: { 'Content-Type': 'application/wasm' } });
    }));
  });
  afterAll(() => vi.unstubAllGlobals());

  it('executes every registered text, developer and tabular tool with a valid sample', async () => {
    const csv = 'name,age,city\nAnn,30,Paris\nEve,7,Boulder';
    const text = 'Hello, World!\nGoodbye, Moon!';
    const json = '{"a":3}';
    const workbook = (await textHandlers['data.convert']({ text: csv, to: 'xlsx' }, noFiles)).artifacts![0];
    const chosen = new Map([
      ['text', new File([text], 'fixture.txt')],
      ['workbook', new File([workbook.blob], 'fixture.xlsx')],
    ]);
    const ctx = { file(ref: unknown) {
      const file = chosen.get(String(ref));
      if (!file) throw new Error('Unexpected input: ' + ref);
      return file;
    } };
    const cases: Record<string, Record<string, unknown>> = {
      'text.diff': { original: 'A', changed: 'B' },
      'text.replace': { text, find: 'World' },
      'text.filter_lines': { text, pattern: 'World' },
      'text.extract': { file: 'text' },
      'text.encoding': { file: 'text' },
      'text.lorem': {},
      'data.columns': { text: csv, operation: 'rename', mapping: 'age=years' },
      'data.validate': { text: csv, required_columns: 'age' },
      'data.json_to_csv': { text: '[{"id":123}]' },
      'data.spreadsheet': { file: 'workbook' },
      'dev.json': { text: json },
      'dev.convert': { text: json },
      'dev.diff_json': { original: '{}', changed: json },
      'dev.jsonpath': { text: json, query: '$.a' },
      'dev.jq': { text: json, filter: '.a' },
      'dev.json_schema_validate': { text: json, schema: '{"type":"object"}' },
      'dev.yaml': { text: 'a: 3' },
      'dev.toml': { text: 'a = 3' },
      'dev.xml': { text: '<a>3</a>' },
      'dev.sql_format': { text: 'select col from numbers' },
      'dev.number_base': { value: '17' },
      'dev.regex': { text, pattern: '(World)' },
      'dev.random': {}, 'dev.uuid': {}, 'dev.color': {},
      'dev.timestamp': {}, 'dev.datetime': {}, 'dev.timezone': {},
      'dev.jwt': { token: 'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ0ZXN0In0.YWJj' },
      'dev.cron': { expression: '0 10 * * *' },
      'dev.http_request': { text: 'GET / HTTP/1.1\r\nHost: example.test\r\n\r\n' },
      'dev.hmac': { text, key: 'fixture' },
    };
    // The QR and barcode tools live in the image crate and need image fixtures.
    // Tools of their own, and the retired ids that now run a task of a merged tool.
    const ids = Object.keys(textHandlers).filter(id => /^(text|data|dev)\./.test(id) && !/^dev\.(qr_|barcode_)/.test(id)
      && (!retiredTool(id) || id in cases || 'task' in retiredTool(id)!.preset));
    expect(ids.length).toBeGreaterThanOrEqual(64);
    for (const id of ids) {
      const params = cases[id] ?? { text: id.startsWith('data.') ? csv : text };
      await expect(Promise.resolve(textHandlers[id](params, ctx)), id).resolves.toHaveProperty('data');
    }
  });

  it('runs real jq and native parameter validation', async () => {
    const out = await textHandlers['dev.jq']({ text: '[3,1,2]', filter: 'sort | .[]' }, noFiles);
    expect(out.text).toBe('1\n2\n3');
    await expect(textHandlers['text.case']({ text: 'x', case: 'invalid' }, noFiles))
      .rejects.toMatchObject({ code: 'invalid_input', param: 'case' });
  });

  it('keeps Rust regex capture names and replacement semantics', async () => {
    const out = await textHandlers['dev.regex']({
      pattern: '(?P<year>\\d{4})-(\\d{2})', text: 'é 2024-05', replacement: '$2/${year}',
    }, noFiles);
    expect(out.data).toMatchObject({ replaced: 'é 05/2024' });
  });

  it('reads selected bytes through WASI and exports them through a separate job', async () => {
    const file = new File(['a,b\n1,true\n007,'], 'chosen.csv');
    const ctx = { file: (ref: unknown) => { expect(ref).toBe('f_1'); return file; } };
    const out = await textHandlers['data.csv_to_json']({ file: ['f_1'], pretty: false }, ctx);
    expect(out.artifacts?.[0].name).toBe('chosen.json');
    expect(await out.artifacts![0].blob.text()).toBe('[{"a":1,"b":true},{"a":"007","b":null}]');
    const converted = await textHandlers['data.convert']({ text: 'id\n9007199254740993\n42', to: 'xlsx' }, noFiles);
    const artifact = converted.artifacts![0];
    expect(artifact.name).toMatch(/\.xlsx$/);
    const roundTrip = await textHandlers['data.spreadsheet']({ file: 'workbook' }, {
      file: () => new File([artifact.blob], artifact.name),
    });
    expect(roundTrip.data).toMatchObject({ table: { columns: ['id'], rows: [['9007199254740993'], ['42']] } });
  });

  it('receives progress with UTF-8 file names from the WASI instance before completion', async () => {
    const onProgress = vi.fn();
    const chosen = new Map([
      ['one', new File(['a'], 'été.txt')],
      ['two', new File(['b'], '次.txt')],
    ]);
    await textHandlers['files.hash']({ input: ['one', 'two'] }, {
      file: ref => chosen.get(String(ref))!, onProgress,
    });
    expect(onProgress.mock.calls.map(([update]) => update)).toEqual([
      { progress: 0.5, message: 'été.txt' }, { progress: 1, message: '次.txt' },
    ]);
  });

  it('generates UUIDs with working WASI clocks and randomness', async () => {
    const run = () => textHandlers['dev.uuid']({ version: 'v7' }, noFiles);
    const a = await run();
    const b = await run();
    expect(a.text).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i);
    expect(b.text).not.toBe(a.text);
  });
});
