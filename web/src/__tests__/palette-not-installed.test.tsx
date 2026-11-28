import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import type { AvailableTool } from '../lib/types';
import { makeDoc } from '../lib/search';
import { tool as installed } from './fixtures';

window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;
Element.prototype.scrollIntoView ??= () => undefined;

const avail = (over: Partial<AvailableTool> = {}): AvailableTool => ({
  id: 'text.upper', name: 'Upper case', description: 'Make text upper case', keywords: ['caps'], category: 'text',
  source: 'pack', pack: 'text', version: '1.0.0', permissions: [], requires: [], platforms: [], can_install: true, ...over,
});
const upper = installed({ id: 'text.upper_installed', name: 'Upper words' });
const calls: string[] = [];
let tools: AvailableTool[] = [];
const added: string[] = [];
/** Ids the refreshed tool list leaves out (hidden by the caller's policy). */
let hidden: string[] = [];
const report = (id: string) => ({ id, name: id, version: '1', sha256: 'x', passed: true, loaded: true, trusted: true, tests: [] });
const app = {
  isAdmin: true, isServer: true, toolMap: new Map(), categories: [], categoryLabel: (c: string) => c,
  docs: [{ doc: makeDoc(upper, 'Text'), item: upper }],
  reloadTools: vi.fn(async () => { calls.push('reload'); return added.filter((id) => !hidden.includes(id)).map((id) => installed({ id, name: id })); }),
  backend: {
    availableTools: vi.fn(async () => ({ tools })),
    setPack: vi.fn(async (id: string, on: boolean) => { calls.push(`pack:${id}:${on}`); added.push(...tools.filter((t) => t.pack === id).map((t) => t.id)); return { packs: [] }; }),
    storeInstall: vi.fn(async (id: string, pin?: object) => { calls.push(`store:${id}:${JSON.stringify(pin)}`); added.push(id); return report(id); }),
  },
};
vi.mock('../lib/app', () => ({ useApp: () => app, notifyToolsChanged: () => undefined }));
vi.mock('../components/toast', () => ({ toast: Object.assign((m: string) => calls.push(`info:${m}`), { success: () => undefined, error: (m: string) => calls.push(`error:${m}`) }) }));
vi.mock('../lib/assistant/useAssistant', () => ({ looksLikeRequest: () => false, useAssistant: () => ({ on: false }) }));
vi.mock('../lib/router', async (orig) => ({ ...(await orig<object>()), navigate: (to: string) => calls.push(`go:${to}`) }));

const { CommandPalette } = await import('../components/CommandPalette');
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const open = async (q: string) => {
  const onClose = vi.fn(() => calls.push('close'));
  render(<CommandPalette open onClose={onClose} initialQuery={q} />);
  await flush();
};
const labels = () => screen.getAllByRole('option').map((o) => o.textContent ?? '');

afterEach(() => { cleanup(); calls.length = 0; tools = []; added.length = 0; hidden = []; });

describe('Command palette: not-installed tools', () => {
  it('lists matches after installed ones, badged Not installed', async () => {
    tools = [avail()];
    await open('upper');
    const all = labels();
    expect(all[0]).toContain('Upper words');
    expect(all[1]).toContain('Upper case');
    expect(all[1]).toContain('Not installed');
    expect(screen.getByText('Not installed', { selector: '.palette-section' })).toBeTruthy();
  });

  it('turns the pack on and opens the tool without a reload', async () => {
    tools = [avail()];
    await open('upper case');
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    expect(calls).toEqual(['pack:text:true', 'reload', 'close', expect.stringContaining('text.upper')]);
  });

  it('asks before a store install, listing permissions and requirements', async () => {
    tools = [avail({ id: 'data.weather', name: 'Weather', description: 'Rain or shine', source: 'store', pack: undefined, sha256: 'abc123', permissions: ['network'], requires: ['curl'] })];
    await open('weather');
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    expect(screen.getByText('Install Weather?')).toBeTruthy();
    expect(screen.getByText(/network/)).toBeTruthy();
    expect(screen.getByText(/curl/)).toBeTruthy();
    expect(screen.getByText('1.0.0')).toBeTruthy();
    expect(calls).toEqual([]);
    fireEvent.click(screen.getAllByRole('button', { name: 'Install' }).at(-1)!);
    await flush();
    expect(calls).toEqual(['store:data.weather:{"version":"1.0.0","sha256":"abc123"}', 'reload', 'close', expect.stringContaining('data.weather')]);
  });

  it('says the tool was installed but hidden when the caller\'s policy denies it', async () => {
    tools = [avail({ id: 'data.weather', name: 'Weather', description: 'Rain or shine', source: 'store', pack: undefined, sha256: 'abc123', permissions: ['network'] })];
    hidden = ['data.weather'];
    await open('weather');
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    fireEvent.click(screen.getAllByRole('button', { name: 'Install' }).at(-1)!);
    await flush();
    expect(calls).toEqual([
      'store:data.weather:{"version":"1.0.0","sha256":"abc123"}', 'reload', 'close',
      'info:Installed Weather, but your tool policy hides it from you. Ask an admin to allow it.',
    ]);
    expect(calls.some((c) => c.startsWith('go:'))).toBe(false);
  });

  it('refetches the store after a refused install so a retry pins what it has now', async () => {
    tools = [avail({ id: 'data.weather', name: 'Weather', source: 'store', pack: undefined, sha256: 'abc123' })];
    await open('weather');
    app.backend.storeInstall.mockRejectedValueOnce(new Error('changed in the tool store since it was reviewed'));
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    tools = [avail({ id: 'data.weather', name: 'Weather', source: 'store', pack: undefined, version: '2.0.0', sha256: 'def456' })];
    fireEvent.click(screen.getAllByRole('button', { name: 'Install' }).at(-1)!);
    await flush();
    expect(calls).toEqual([expect.stringMatching(/^error:Weather: .*changed in the tool store/)]);
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    expect(screen.getByText('2.0.0')).toBeTruthy();
    fireEvent.click(screen.getAllByRole('button', { name: 'Install' }).at(-1)!);
    await flush();
    expect(calls[1]).toBe('store:data.weather:{"version":"2.0.0","sha256":"def456"}');
  });

  it('does not open a listed tool the caller may not use', async () => {
    tools = [avail()];
    await open('upper case');
    app.reloadTools.mockImplementationOnce(async () => { calls.push('reload'); return [installed({ id: 'text.upper', name: 'Upper case', permitted: false })]; });
    fireEvent.click(screen.getByRole('button', { name: 'Install' }));
    await flush();
    expect(calls).toEqual(['pack:text:true', 'reload', 'close', expect.stringMatching(/^info:Installed Upper case/)]);
  });

  it('shows Ask your admin to users who may not install', async () => {
    tools = [avail({ can_install: false })];
    await open('upper case');
    expect(screen.getByText('Ask your admin')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Install' })).toBeNull();
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Enter' });
    await flush();
    expect(calls).toEqual([]);
  });
});
