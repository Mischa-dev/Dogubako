import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import ToolPage from '../tools/ToolPage';
import { navigate } from '../lib/router';
import type { JobView, ToolInfo } from '../lib/types';

const mock = vi.hoisted(() => ({ app: {} as any, run: vi.fn(), pickFiles: vi.fn() }));
vi.mock('../lib/app', () => ({ useApp: () => mock.app }));
vi.mock('../tools/ToolTopRow', () => ({ ToolTopRow: () => null }));

const file = { ref: 'probe-ref', name: 'probe.png', size: 68, mime: 'image/png' };
const crop = {
  id: 'image.crop', name: 'Crop Image', description: 'Crop images', ui: 'crop', category: 'image',
  requires: [], permissions: [], availability: { available: true, platform_supported: true },
  params: [
    { name: 'input', label: 'Images', type: 'file', required: true, accept: ['image/*'], multiple: true },
    { name: 'mode', label: 'Mode', type: 'enum', default: 'rect',
      options: [{ value: 'rect', label: 'Rectangle' }, { value: 'aspect', label: 'Aspect ratio' }] },
    ...['x', 'y', 'width', 'height'].map((name) => ({ name, label: name, type: 'integer' })),
  ],
} as unknown as ToolInfo;
const detect = { ...crop, id: 'image.face_detect', name: 'Detect Faces', ui: null,
  params: [{ name: 'input', label: 'Face source', type: 'file', required: true, accept: ['image/*'] }],
} as unknown as ToolInfo;
const redact = { ...detect, id: 'image.redact', name: 'Redact Image',
  params: [{ name: 'input', label: 'Redaction source', type: 'file', required: true, accept: ['image/png'] }],
} as unknown as ToolInfo;

function deferred() {
  let finish!: (job: JobView) => void;
  const done = new Promise<JobView>((resolve) => { finish = resolve; });
  return { done, finish, cancel: vi.fn(async () => {}) };
}

function setup(tool = crop, history?: { describeFile: () => Promise<typeof file>; listJobs: () => Promise<JobView[]> }) {
  const pending = deferred();
  mock.run.mockReset().mockReturnValue(pending);
  mock.pickFiles.mockReset().mockResolvedValue([file]);
  mock.app = { toolMap: new Map([[crop.id, crop], [detect.id, detect], [redact.id, redact]]),
    backend: { mode: 'local', fileUrl: () => '/probe.png', pickFiles: mock.pickFiles, run: mock.run, ...history }, status: {} };
  navigate(`/tool/${tool.id}${history ? '?job=past-crop' : ''}`, { replace: true });
  render(<ToolPage toolId={tool.id} />);
  return pending;
}

const radio = (name: string) => screen.getByRole('radio', { name }) as HTMLButtonElement;
const remove = (name: string) => screen.queryByRole('button', { name: `Remove ${name}` });
async function pick(name: string) {
  fireEvent.click(await screen.findByRole('button', { name }));
  await screen.findByRole('button', { name: 'Remove probe.png' });
}
async function settle(pending: ReturnType<typeof deferred>, status: JobView['status'], tool = crop) {
  await act(async () => pending.finish({ id: 'probe-run', tool_id: tool.id, status, created_at: 0 }));
}

beforeEach(() => {
  vi.stubGlobal('matchMedia', () => ({ matches: false }));
  HTMLElement.prototype.scrollIntoView = vi.fn();
});
afterEach(() => { cleanup(); vi.unstubAllGlobals(); Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView'); });

it('keeps the selected file across both views and submits the original ref', async () => {
  const pending = setup();
  await pick('Images');
  fireEvent.click(radio('All options'));
  expect(remove(file.name)).not.toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Run' }));
  expect(mock.run).toHaveBeenCalledWith(crop.id, expect.objectContaining({ input: [file.ref] }), expect.anything());
  await settle(pending, 'succeeded');
  fireEvent.click(radio('Visual'));
  await screen.findByRole('button', { name: 'Crop' });
  expect(remove(file.name)).not.toBeNull();
  fireEvent.click(remove(file.name)!);
  fireEvent.click(radio('All options'));
  expect(remove(file.name)).toBeNull();
});

it('prevents a mode change from cancelling a job, while explicit Cancel still calls the backend', async () => {
  const pending = setup();
  await pick('Images');
  fireEvent.click(screen.getByRole('button', { name: 'Crop' }));
  const options = radio('All options');
  expect(options.disabled).toBe(true);
  fireEvent.click(options);
  fireEvent.keyDown(radio('Visual'), { key: 'ArrowRight' });
  expect(radio('Visual').getAttribute('aria-checked')).toBe('true');
  expect(pending.cancel).not.toHaveBeenCalled();
  const cancel = screen.getByRole('button', { name: 'Cancel' });
  fireEvent.click(cancel);
  expect(pending.cancel).toHaveBeenCalledTimes(1);
  await settle(pending, 'cancelled');
  await waitFor(() => expect(options.disabled).toBe(false));
  fireEvent.click(options);
  expect(remove(file.name)).not.toBeNull();
  expect(pending.cancel).toHaveBeenCalledTimes(1);
});

it('keeps a batch in All options instead of dropping files to enter Visual', async () => {
  setup();
  await screen.findByRole('radio', { name: 'Visual' });
  fireEvent.click(radio('All options'));
  mock.pickFiles.mockResolvedValue([file, { ...file, ref: 'other', name: 'other.png' }]);
  await pick('Images');
  await screen.findByRole('button', { name: 'Remove other.png' });
  expect(radio('Visual').disabled).toBe(true);
  fireEvent.click(remove('other.png')!);
  expect(radio('Visual').disabled).toBe(false);
  fireEvent.click(radio('Visual'));
  await screen.findByRole('button', { name: 'Crop' });
  expect(remove(file.name)).not.toBeNull();
});

it('carries a compatible file into the distinct Face Redact schema and protects auto-detection', async () => {
  const pending = setup(detect);
  await screen.findByRole('radio', { name: 'Visual' });
  fireEvent.click(radio('All options'));
  await pick('Face source');
  expect(mock.run).not.toHaveBeenCalled();
  fireEvent.click(radio('Visual'));
  await screen.findByRole('button', { name: 'Remove probe.png' });
  expect(mock.run).toHaveBeenCalledWith(detect.id, { input: file.ref }, expect.anything());
  expect(radio('All options').disabled).toBe(true);
  expect(pending.cancel).not.toHaveBeenCalled();
  await settle(pending, 'succeeded', detect);
  fireEvent.click(radio('All options'));
  expect(remove(file.name)).not.toBeNull();
});

it('waits for a History restore before switching and never restores a deliberately removed file', async () => {
  let describe!: (value: typeof file) => void;
  const describeFile = vi.fn(() => new Promise<typeof file>((resolve) => { describe = resolve; }));
  const listJobs = vi.fn(async (): Promise<JobView[]> => [{
    id: 'past-crop', tool_id: crop.id, status: 'succeeded', created_at: 0, params: { input: [file.ref], mode: 'rect' },
  }]);
  const pending = setup(crop, { describeFile, listJobs });
  await waitFor(() => expect(describeFile).toHaveBeenCalledWith(file.ref));
  const options = radio('All options');
  expect(options.disabled).toBe(true);
  fireEvent.click(options);
  fireEvent.keyDown(radio('Visual'), { key: 'ArrowRight' });
  expect(radio('Visual').getAttribute('aria-checked')).toBe('true');
  await act(async () => describe(file));
  await waitFor(() => expect(options.disabled).toBe(false));
  fireEvent.click(options);
  expect(remove(file.name)).not.toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Run' }));
  expect(mock.run).toHaveBeenCalledWith(crop.id, expect.objectContaining({ input: [file.ref] }), expect.anything());
  await settle(pending, 'succeeded');
  fireEvent.click(remove(file.name)!);
  fireEvent.click(radio('Visual'));
  await screen.findByRole('button', { name: 'Crop' });
  fireEvent.click(radio('All options'));
  expect(remove(file.name)).toBeNull();
  expect(listJobs).toHaveBeenCalledTimes(1);
});

it('unlocks switching when a History lookup fails', async () => {
  let fail!: (reason: Error) => void;
  const listJobs = vi.fn(() => new Promise<JobView[]>((_, reject) => { fail = reject; }));
  const describeFile = vi.fn(async () => file);
  setup(crop, { listJobs, describeFile });
  await waitFor(() => expect(listJobs).toHaveBeenCalledTimes(1));
  expect(radio('All options').disabled).toBe(true);
  await act(async () => fail(new Error('History unavailable')));
  await waitFor(() => expect(radio('All options').disabled).toBe(false));
  fireEvent.click(radio('All options'));
  expect(radio('All options').getAttribute('aria-checked')).toBe('true');
  expect(describeFile).not.toHaveBeenCalled();
});
