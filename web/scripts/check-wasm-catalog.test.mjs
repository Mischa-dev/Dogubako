// @vitest-environment node
import { expect, it } from 'vitest';
import { checkWasmCatalog } from './check-wasm-catalog.mjs';

const spec = {
  id: 'test.convert', params: [{ name: 'format', type: 'enum', default: 'txt', options: [{ value: 'txt', label: 'Text' }] }],
  output: { kind: 'files' },
};

it('accepts only the supported subset and compares JSON independent of object key order', () => {
  const nativeOnly = { id: 'native.other' };
  checkWasmCatalog([{ output: spec.output, params: spec.params, id: spec.id }], [nativeOnly, spec]);
});

it.each([
  ['parameter default', s => { s.params[0].default = 'md'; }, 'default'],
  ['enum choice', s => { s.params[0].options[0].label = 'Markdown'; }, 'label'],
  ['output kind', s => { s.output.kind = 'data'; }, 'kind'],
])('reports a changed %s under a stable tool ID', (_name, change, field) => {
  const guest = structuredClone(spec);
  change(guest);
  expect(() => checkWasmCatalog([guest], [spec])).toThrow(new RegExp('test\\.convert[\\s\\S]+' + field));
});

it('rejects missing and duplicate IDs', () => {
  expect(() => checkWasmCatalog([spec], [])).toThrow(/absent from site/);
  expect(() => checkWasmCatalog([spec, spec], [spec])).toThrow(/Duplicate tool/);
  expect(() => checkWasmCatalog([spec], [spec, spec])).toThrow(/Duplicate ID/);
});
