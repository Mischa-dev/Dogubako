import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { ASSISTANT_DEFAULT, assistantSettings } from '../lib/assistant/settings';

window.matchMedia ??= ((q: string) => ({ matches: false, media: q, addEventListener() {}, removeEventListener() {} })) as unknown as typeof window.matchMedia;

const backend = (server: boolean) => ({
  mode: server ? 'server' : 'desktop',
  assistantInfo: async () => ({ enabled: true, server_provider: server ? { model: 'house-model' } : null, private_network: true }),
  assistantChat: vi.fn(),
  assistantModels: vi.fn(),
});
let app: { isServer: boolean; backend: ReturnType<typeof backend> };
vi.mock('../lib/app', () => ({ useApp: () => app }));

const { AssistantSettingsPanel, ModelChip } = await import('../components/ModelPicker');
const flush = () => act(async () => { await new Promise((r) => setTimeout(r, 0)); });
const start = async (server: boolean, ui = <AssistantSettingsPanel />) => {
  app = { isServer: server, backend: backend(server) };
  render(ui);
  await flush();
};
const note = () => document.getElementById('nl-destination')!.textContent!;
const provider = (name: RegExp) => screen.getByRole('radio', { name });

beforeEach(() => act(() => assistantSettings.set(() => ({ ...ASSISTANT_DEFAULT, enabled: true }))));
afterEach(() => {
  // Showing where requests go must not send any.
  expect(app.backend.assistantChat).not.toHaveBeenCalled();
  expect(app.backend.assistantModels).not.toHaveBeenCalled();
  cleanup();
});

describe('model destination in Settings', () => {
  it('follows the provider and its address as they change', async () => {
    await start(false);
    expect(note()).toContain('OpenAI (api.openai.com)');
    fireEvent.click(provider(/^Ollama/));
    expect(note()).toContain('a program on this device (localhost:11434)');
    expect(provider(/^Ollama/).textContent).toContain('This device');

    const url = screen.getByLabelText('Base URL');
    expect(url.getAttribute('aria-describedby')).toBe('nl-destination');
    fireEvent.change(url, { target: { value: 'http://192.168.1.20:11434/v1' } });
    expect(note()).toContain('another computer, 192.168.1.20:11434');
    expect(provider(/^Ollama/).textContent).not.toContain('This device');
    expect(document.body.textContent).not.toMatch(/nothing leaves your machine/i);

    fireEvent.change(url, { target: { value: 'nonsense' } });
    expect(note()).toContain('nothing is sent');
  });

  it('on a server, tells its localhost and the administrator’s model apart from this computer', async () => {
    await start(true);
    fireEvent.click(provider(/^Ollama/));
    expect(note()).toContain('not on your own computer');
    expect(provider(/^Ollama/).textContent).toContain('On the server');
    fireEvent.click(provider(/^This server/));
    expect(note()).toContain('the model this server’s administrator chose');
  });
});

describe('model destination in the model menu', () => {
  it('is shown for each model before switching to it', async () => {
    act(() => assistantSettings.set((s) => ({
      ...s,
      configs: { ollama: { baseUrl: 'http://10.0.0.5:11434/v1', apiKey: '', model: 'llama' } },
      recent: [{ provider: 'ollama', model: 'llama' }],
    })));
    await start(false, <ModelChip />);
    fireEvent.click(screen.getByRole('button', { name: /GPT-6 Luna/ }));
    expect(screen.getByRole('menuitem', { name: /llama/ }).textContent).toContain('Ollama at 10.0.0.5:11434');
  });
});
