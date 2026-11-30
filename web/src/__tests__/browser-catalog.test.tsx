import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { browserCatalog } from '../lib/browserCatalog';
import { assistantInfo } from '../lib/assistant/useAssistant';
import type { Backend } from '../lib/backend';
import { TextOutput } from '../results/TextOutput';
import SettingsPage from '../pages/Settings';

const backend = { mode: 'browser', assistantInfo: vi.fn() };
vi.mock('../lib/app', () => ({ useApp: () => ({ backend, isServer: false }) }));
afterEach(cleanup);

it('offers only registered handlers, using fresh copies of native form schemas', () => {
  const [tool] = browserCatalog(['text.case']);
  expect(tool).toMatchObject({ id: 'text.case', execution: 'browser', availability: { available: true } });
  expect(tool.params.find((p) => p.name === 'text')).toMatchObject({ type: 'text', required: true });
  tool.params.length = 0;
  expect(browserCatalog(['text.case'])[0].params.length).toBeGreaterThan(0);
  expect(() => browserCatalog(['text.future'])).toThrow('text.future');
});

it('shows only browser settings, even when opening a hosted section by URL', async () => {
  render(<SettingsPage section="models" />);
  expect(screen.getByText('Appearance')).toBeTruthy();
  expect(screen.getByRole('link', { name: 'General' })).toBeTruthy();
  expect(screen.getByRole('link', { name: 'About' })).toBeTruthy();
  expect(screen.queryByRole('link', { name: 'Models' })).toBeNull();
  expect(screen.queryByRole('link', { name: 'Plain words' })).toBeNull();
  expect(await assistantInfo(backend as unknown as Backend)).toMatchObject({ enabled: false });
  expect(backend.assistantInfo).not.toHaveBeenCalled();
});

it('keeps a local HTML preview self-contained and leaves its downloadable source intact', () => {
  const source = '<p><a href="https://example.com">Read</a></p><img src="https://example.com/image">';
  render(<TextOutput text={source} mime="text/html" localOnly />);
  const frame = screen.getByTitle('Rendered output preview');
  expect(frame.getAttribute('sandbox')).toBe('');
  const doc = new DOMParser().parseFromString(frame.getAttribute('srcdoc')!, 'text/html');
  expect(doc.querySelector('meta[http-equiv]')?.getAttribute('content')).toContain("default-src 'none'");
  expect(doc.querySelector('a')?.hasAttribute('href')).toBe(false);
  expect(doc.body.textContent).toBe('Read');
});
