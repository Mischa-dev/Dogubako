import { describe, expect, it } from 'vitest';
import { destinationOf } from '../lib/assistant/destination';
import { ASSISTANT_DEFAULT, type AssistantSettings } from '../lib/assistant/settings';
import type { ProviderId } from '../lib/assistant/providers';

const at = (provider: ProviderId, baseUrl?: string): AssistantSettings => ({
  ...ASSISTANT_DEFAULT, provider, configs: baseUrl === undefined ? {} : { [provider]: { baseUrl, apiKey: 'sk-secret', model: 'm' } },
});
const desktop = (p: ProviderId, url?: string) => destinationOf(at(p, url), false);
const server = (p: ProviderId, url?: string) => destinationOf(at(p, url), true);

describe('where model requests go', () => {
  it('names this device for a local preset left as it is', () => {
    const d = desktop('ollama');
    expect(d).toMatchObject({ kind: 'device', host: 'localhost:11434', short: 'Ollama on this device' });
    expect(d.disclosure).toContain('a program on this device (localhost:11434)');
    expect(desktop('lmstudio')).toMatchObject({ kind: 'device', host: 'localhost:1234' });
  });

  it('names the other computer once a local preset points at one', () => {
    for (const on of [desktop, server]) {
      const d = on('ollama', 'http://192.168.1.20:11434/v1');
      expect(d).toMatchObject({ kind: 'other', host: '192.168.1.20:11434', short: 'Ollama at 192.168.1.20:11434' });
      expect(d.disclosure).toContain('go to another computer, 192.168.1.20:11434.');
      expect(d.disclosure).not.toContain('this device (');
    }
    expect(desktop('lmstudio', 'https://models.example.com/v1')).toMatchObject({ kind: 'other', host: 'models.example.com' });
  });

  it('never calls a server’s localhost the person’s own computer', () => {
    const d = server('ollama');
    expect(d).toMatchObject({ kind: 'server-host', short: 'Ollama on the server' });
    expect(d.disclosure).toContain('a program on the Dogubako server (localhost:11434), not on your own computer');
    expect(d.disclosure).not.toContain('this device');
  });

  it('says the administrator’s choice is unknown instead of guessing', () => {
    const d = server('server');
    expect(d).toMatchObject({ kind: 'admin', host: null });
    expect(d.disclosure).toContain('administrator chose');
    expect(d.disclosure).toContain('may run on another computer or at an outside company');
  });

  it('uses a hosted preset’s name only for its own address', () => {
    expect(desktop('openai')).toMatchObject({ kind: 'other', host: 'api.openai.com', short: 'OpenAI' });
    const d = desktop('openai', 'https://proxy.example.com/v1');
    expect(d.short).toBe('OpenAI at proxy.example.com');
    expect(d.disclosure).toContain('another computer, proxy.example.com');
    expect(d.disclosure).not.toContain('OpenAI');
  });

  it('handles custom endpoints like any other', () => {
    expect(desktop('custom', 'https://llm.example.org:8443/openai/v1')).toMatchObject({ kind: 'other', host: 'llm.example.org:8443', short: 'Custom at llm.example.org:8443' });
    expect(desktop('custom', 'http://127.0.0.1:8080/v1')).toMatchObject({ kind: 'device', host: '127.0.0.1:8080' });
  });

  it('recognizes every way to write this computer, and nothing that only looks like it', () => {
    for (const h of ['localhost', 'LOCALHOST', 'localhost.', 'ai.localhost', '127.0.0.1', '127.9.8.7', '127.1', '0x7f000001', '0.0.0.0', '[::1]', '[::]', '[::ffff:127.0.0.1]']) {
      expect(desktop('custom', `http://${h}:1/v1`).kind, h).toBe('device');
    }
    for (const h of ['localhost.example.com', 'notlocalhost', '127.0.0.1.example.com', '128.0.0.1', '10.0.0.5', '[fe80::1]', '[::ffff:10.0.0.5]', 'ollama', 'nas.local']) {
      expect(desktop('custom', `http://${h}:1/v1`).kind, h).toBe('other');
    }
  });

  it('says nothing is sent for an empty address or one the relay refuses', () => {
    expect(desktop('custom')).toMatchObject({ kind: 'none', host: null });
    expect(desktop('custom').disclosure).toBe('There is no base URL yet, so nothing is sent.');
    for (const url of ['not a url', 'localhost:11434/v1', 'ftp://example.com/v1', 'http://', 'https://example.com/v1?', 'https://example.com/v1#x']) {
      const d = desktop('custom', url);
      expect(d, url).toMatchObject({ kind: 'none', host: null });
      expect(d.disclosure).toContain('nothing is sent');
    }
  });

  it('never repeats credentials, keys, paths or queries from the address', () => {
    const all = ['https://alice:hunter2@example.com/v1', 'https://example.com/v1?key=hunter2', 'https://example.com/hunter2/v1', 'http://localhost:1/hunter2']
      .flatMap((url) => [desktop('custom', url), server('custom', url)]);
    for (const d of all) expect(JSON.stringify(d)).not.toMatch(/hunter2|alice|sk-secret/);
  });

  it('says for every destination that files are not uploaded but their text can be sent', () => {
    for (const d of [desktop('ollama'), desktop('openai'), desktop('custom', 'http://10.0.0.5/v1'), server('ollama'), server('server')]) {
      expect(d.disclosure).toContain('file names and tool results, which can include text taken from your files');
      expect(d.disclosure).toContain('are not uploaded to the model');
    }
  });
});
