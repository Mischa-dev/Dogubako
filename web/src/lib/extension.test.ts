import { describe, expect, it, vi } from 'vitest';
import { applyHandoff, isExtension, type HandoffTarget } from './extension';

function target(tools: string[] = ['image.convert']) {
  const refs = [{ ref: 'r1', name: 'photo.png', size: 3, mime: 'image/png' }];
  const t = {
    backend: { uploadFiles: vi.fn(async (_files: File[]) => refs) },
    toolMap: new Map(tools.map((id) => [id, { id }])),
    openFiles: vi.fn(),
    openTool: vi.fn(),
    notify: vi.fn(),
  };
  return { t: t as unknown as HandoffTarget & typeof t, refs };
}
const file = { name: 'photo.png', type: 'image/png', blob: new Blob(['png'], { type: 'image/png' }) };

describe('extension handoff', () => {
  it('is off outside an extension page', () => {
    expect(isExtension()).toBe(false);
  });

  it('opens the named tool with the files and settings', async () => {
    const { t, refs } = target();
    await applyHandoff({ files: [file], tool: 'image.convert', params: { format: 'webp' } }, t);
    const uploaded = t.backend.uploadFiles.mock.calls[0][0] as File[];
    expect(uploaded[0].name).toBe('photo.png');
    expect(uploaded[0].type).toBe('image/png');
    expect(t.openTool).toHaveBeenCalledWith('image.convert', refs, { format: 'webp' });
    expect(t.openFiles).not.toHaveBeenCalled();
  });

  it('falls back to the drop screen when this edition lacks the tool', async () => {
    const { t, refs } = target([]);
    await applyHandoff({ files: [file], tool: 'image.remove_background' }, t);
    expect(t.openFiles).toHaveBeenCalledWith(refs);
    expect(t.openTool).not.toHaveBeenCalled();
  });

  it('explains a file the extension could not read', async () => {
    const { t } = target();
    await applyHandoff({ files: [], error: 'The site answered 403', source: 'https://example.com/a.png' }, t);
    expect(t.notify).toHaveBeenCalledWith('The site answered 403 (https://example.com/a.png)', 'error');
    expect(t.backend.uploadFiles).not.toHaveBeenCalled();
  });
});
