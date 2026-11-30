import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { JobView, ToolInfo } from '../lib/types';
import { tool } from './fixtures';

window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;

// Every run, and whether it was recorded in History (not ephemeral).
const runs: { toolId: string; recorded: boolean }[] = [];
const cancelled: string[] = [];
let hold: Promise<void> | null = null;
let holdLive: Promise<void> | null = null;
const backend = {
  mode: 'server',
  run: (toolId: string, params: Record<string, unknown>, opts: { ephemeral?: boolean } = {}) => {
    runs.push({ toolId, recorded: !opts.ephemeral });
    const id = `j_${runs.length}`;
    const wait = opts.ephemeral ? holdLive : hold;
    const data = toolId === 'system.cpu' ? { cpu: { usage_percent: 12.5 } } : toolId === 'dev.regex' ? { matches: [], group_names: [] } : { ratio: 4.5 };
    const job = { id, tool_id: toolId, status: 'succeeded', created_at: 0, params, result: { text: null, data, artifacts: [], warnings: [], duration_ms: 1 } } as unknown as JobView;
    let stop!: () => void;
    const stopped = new Promise<JobView>((r) => { stop = () => r({ ...job, status: 'cancelled' } as JobView); });
    const done = wait ? Promise.race([wait.then(() => job), stopped]) : Promise.resolve(job);
    return { done, cancel: async () => { cancelled.push(id); stop(); } };
  },
  fileUrl: () => 'about:blank',
  artifactUrl: () => 'about:blank',
  listJobs: async () => [],
};
const toolMap = new Map<string, ToolInfo>();
vi.mock('../lib/app', () => ({ useApp: () => ({ backend, toolMap, tools: [...toolMap.values()], visibleTools: [...toolMap.values()], categories: [], categoryLabel: (id: string) => id, docs: [], me: null, status: {}, isServer: true, isAdmin: false }) }));

const { default: Regex } = await import('../tools/special/Regex');
const { default: Qr } = await import('../tools/special/Qr');
const { default: ColorTool } = await import('../tools/special/ColorTool');
const { default: SystemDash } = await import('../tools/special/SystemDash');
const { default: ToolPage } = await import('../tools/ToolPage');
const { GenericTool } = await import('../tools/GenericTool');
const { prefs } = await import('../lib/store');

afterEach(() => {
  cleanup();
  runs.length = 0;
  cancelled.length = 0;
  hold = null;
  holdLive = null;
  vi.useRealTimers();
  prefs.set((p) => ({ ...p, history: true }));
});

const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const regexTool = tool({
  id: 'dev.regex', name: 'Regex Tester', category: 'dev', ui: 'regex',
  params: [
    { name: 'pattern', label: 'Pattern', type: 'text', required: true },
    { name: 'text', label: 'Test text', type: 'text', multiline: true, required: true },
  ],
});
const contrastTool = tool({
  id: 'design.contrast', name: 'Contrast Checker', category: 'design', ui: 'color',
  params: [
    { name: 'foreground', label: 'Foreground', type: 'color', default: '#000000' },
    { name: 'background', label: 'Background', type: 'color', default: '#ffffff' },
  ],
});
const cpuTool = tool({ id: 'system.cpu', name: 'CPU Info', category: 'system', ui: 'system' });

describe('live tools and History', () => {
  it('protects an immediate QR submission from queued previews and resumes previewing later edits', async () => {
    vi.useFakeTimers();
    const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
    const qr = tool({
      id: 'dev.qr_generate', name: 'QR Code Generator', category: 'dev', ui: 'qr',
      params: [{ name: 'text', label: 'Text', type: 'text', multiline: true, required: true }],
    });
    render(<Qr tool={qr} />);
    const edit = (value: string) => fireEvent.change(screen.getByLabelText(/Text/), { target: { value } });
    let release!: () => void;
    hold = new Promise<void>((r) => { release = r; });
    edit('first code');
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await tick(1000);
    expect(cancelled).toEqual([]);
    expect(runs.map((r) => r.recorded)).toEqual([true]);
    await act(async () => release());
    await tick(1000);
    expect(runs.map((r) => r.recorded)).toEqual([true]);

    hold = new Promise<void>((r) => { release = r; });
    edit('second code');
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    edit('third code');
    await tick(1000);
    expect(runs.map((r) => r.recorded)).toEqual([true, true]);
    await act(async () => release());
    await tick(1000);
    expect(runs.map((r) => r.recorded)).toEqual([true, true, false]);
    expect(cancelled).toEqual([]);
  });

  it('Regex Tester auto-runs without recording and Run now records', async () => {
    render(<Regex tool={regexTool} />);
    expect(screen.getByText(/aren't saved to History/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText(/Pattern/), { target: { value: '\\d+' } });
    fireEvent.change(screen.getByLabelText('Test text'), { target: { value: 'a 12' } });
    await waitFor(() => expect(runs.length).toBeGreaterThan(0));
    expect(runs.every((r) => !r.recorded)).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await flush();
    expect(runs.at(-1)).toEqual({ toolId: 'dev.regex', recorded: true });
    expect(screen.getByRole('button', { name: 'Reset' })).toBeTruthy();
  });

  it('Contrast Checker has Run now, Ctrl+Enter records too', async () => {
    render(<ColorTool tool={contrastTool} />);
    await waitFor(() => expect(runs.length).toBe(1));
    expect(runs[0].recorded).toBe(false);
    fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true });
    await flush();
    expect(runs.at(-1)?.recorded).toBe(true);
    expect(screen.getByRole('button', { name: 'Run now' })).toBeTruthy();
  });

  it('system dashboard polls are not recorded; Run now and Ctrl+Enter are', async () => {
    render(<SystemDash tool={cpuTool} />);
    await flush();
    expect(runs).toEqual([{ toolId: 'system.cpu', recorded: false }]);
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await flush();
    expect(runs.at(-1)?.recorded).toBe(true);
    expect(screen.getByText(/Live · updated/)).toBeTruthy();
    fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true });
    await flush();
    expect(runs.filter((r) => r.recorded)).toHaveLength(2);
    expect(screen.getByText(/aren't saved to History/)).toBeTruthy();
  });

  it('a scheduled poll waits for a slow Run now instead of cancelling it', async () => {
    vi.useFakeTimers();
    let release!: () => void;
    render(<SystemDash tool={cpuTool} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    expect(runs).toHaveLength(1);
    hold = new Promise<void>((r) => { release = r; });
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
    expect(runs).toHaveLength(2);
    expect(cancelled).toEqual([]);
    await act(async () => { release(); await vi.advanceTimersByTimeAsync(0); });
    await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
    expect(runs).toHaveLength(3);
    expect(runs[2].recorded).toBe(false);
    expect(cancelled).toEqual([]);
  });

  it('Ctrl+Enter during an in-flight poll replaces it with a recorded run, then polling resumes', async () => {
    vi.useFakeTimers();
    const tick = (ms: number) => act(async () => { await vi.advanceTimersByTimeAsync(ms); });
    holdLive = new Promise<void>(() => undefined);
    render(<SystemDash tool={cpuTool} />);
    await tick(0);
    expect(runs).toEqual([{ toolId: 'system.cpu', recorded: false }]);
    fireEvent.keyDown(window, { key: 'Enter', ctrlKey: true });
    await tick(0);
    expect(runs.at(-1)).toEqual({ toolId: 'system.cpu', recorded: true });
    expect(cancelled).toEqual(['j_1']);
    expect(screen.getByText(/Live · updated/)).toBeTruthy();
    holdLive = null;
    await tick(3000);
    expect(runs).toHaveLength(3);
    expect(runs[2].recorded).toBe(false);
  });

  it('a live tool keeps Run now during an auto-run, which it replaces', async () => {
    holdLive = new Promise<void>(() => undefined);
    render(<ColorTool tool={contrastTool} />);
    await waitFor(() => expect(runs).toHaveLength(1));
    expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await flush();
    expect(runs.at(-1)?.recorded).toBe(true);
    expect(cancelled).toEqual(['j_1']);
  });

  it('Ctrl+Enter inside a dialog over the tool does not run it', async () => {
    render(<><Regex tool={regexTool} /><div role="dialog" aria-modal="true"><input aria-label="Search" /></div></>);
    await flush();
    const before = runs.length;
    fireEvent.keyDown(screen.getByLabelText('Search'), { key: 'Enter', ctrlKey: true });
    await flush();
    expect(runs).toHaveLength(before);
  });

  it('says so when desktop History is turned off', () => {
    backend.mode = 'desktop';
    prefs.set((p) => ({ ...p, history: false }));
    try {
      render(<Regex tool={regexTool} />);
      expect(screen.getByText(/History is off/)).toBeTruthy();
    } finally { backend.mode = 'server'; }
  });

  it('CSV Viewer says its live previews are not recorded and Run now records', async () => {
    const csv = tool({ id: 'data.csv_view', name: 'CSV Viewer', category: 'data', ui: 'live', params: [{ name: 'text', label: 'CSV text', type: 'text', multiline: true }] });
    render(<GenericTool tool={csv} />);
    expect(screen.getByText(/aren't saved to History/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Run now' }));
    await flush();
    expect(runs.at(-1)).toEqual({ toolId: 'data.csv_view', recorded: true });
  });

  it('special pages show the tool id in their footer', async () => {
    for (const t of [cpuTool, regexTool]) {
      toolMap.set(t.id, t);
      const { unmount } = render(<ToolPage toolId={t.id} />);
      await screen.findByRole('button', { name: 'Run now' });
      expect(screen.getByTitle('Tool id (CLI / API / MCP)').textContent).toBe(t.id);
      unmount();
    }
  });
});
