// ToolSpec is JSON. Compare before browser-specific UI refinements are applied.
import assert from 'node:assert/strict';

export function checkWasmCatalog(guestTools, nativeTools) {
  const native = new Map(nativeTools.map(spec => [spec.id, spec]));
  assert.equal(native.size, nativeTools.length, 'Duplicate ID in the native tool catalog');
  const seen = new Set();
  for (const guest of guestTools) {
    assert(!seen.has(guest.id), `Duplicate tool in the compiled browser engine: ${guest.id}`);
    seen.add(guest.id);
    const spec = native.get(guest.id);
    assert(spec, `The compiled browser tool ${guest.id} is absent from site/public/tools.json`);
    try {
      assert.deepStrictEqual(guest, spec);
    } catch (cause) {
      throw new Error(`The compiled browser ToolSpec for ${guest.id} differs from site/public/tools.json. ` +
        'Regenerate the native catalog with npm run gen:tools in site and check browser-specific refinements.\n' +
        cause.message, { cause });
    }
  }
}
