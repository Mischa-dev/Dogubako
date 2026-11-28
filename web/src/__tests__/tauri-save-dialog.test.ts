import { beforeEach, describe, expect, it, vi } from 'vitest';

const invoke = vi.fn();
const pluginSave = vi.fn();

vi.mock('@tauri-apps/api/core', () => ({ invoke: (cmd: string, args?: unknown) => invoke(cmd, args) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ save: (...a: unknown[]) => pluginSave(...a), open: vi.fn() }));

import { TauriBackend } from '../lib/backend/tauri';

const artifact = { name: 'out.png', path: '/data/outputs/r1/out.png', mime: 'image/png', size: 1 };

describe('desktop single-file save', () => {
  beforeEach(() => {
    invoke.mockReset();
    pluginSave.mockReset();
  });

  // The plugin's save dialog leaks an X11 connection per call on Linux.
  it('asks for the destination through pick_save_path, not the dialog plugin', async () => {
    invoke.mockImplementation(async (cmd: string) => (cmd === 'pick_save_path' ? '/home/me/out.png' : undefined));
    await new TauriBackend().downloadArtifact(artifact);
    expect(pluginSave).not.toHaveBeenCalled();
    expect(invoke.mock.calls).toEqual([
      ['pick_save_path', { defaultName: 'out.png' }],
      ['save_artifact', { src: artifact.path, dest: '/home/me/out.png' }],
    ]);
  });

  it('saves nothing when the dialog is cancelled', async () => {
    invoke.mockResolvedValue(null);
    await new TauriBackend().downloadArtifact(artifact);
    expect(invoke.mock.calls.map((c) => c[0])).toEqual(['pick_save_path']);
  });
});
