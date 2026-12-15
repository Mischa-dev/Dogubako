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

it('keeps link labels and SVG drawing references while removing offline navigation destinations', () => {
  const source = `<svg xmlns="http://www.w3.org/2000/svg" xml:base="https://example.invalid/assets/">
    <defs><path id="mark" d="M1 1h3"/></defs>
    <a href="chapter.html" xlink:href="https://example.invalid/chapter"><text>Chapter</text></a>
    <use xlink:href="#mark"/><use href="other.svg#mark"/>
    <image href="data:image/png;base64,iVBORw0KGgo="/>
    <animate attributeName="opacity" values="0;1"/>
  </svg>
  <math><mi href="https://example.invalid/term">x</mi></math>
  <form action="submit"><button formaction="other">Submit</button></form>
  <template><a href="hidden.html">Hidden link</a></template>`;
  const { rerender } = render(<TextOutput text={source} mime="text/html" localOnly />);
  const doc = () => new DOMParser().parseFromString(
    screen.getByTitle('Rendered output preview').getAttribute('srcdoc')!, 'text/html',
  );
  const local = doc();
  expect(local.querySelector('svg')!.hasAttribute('xml:base')).toBe(false);
  const link = local.querySelector('svg a')!;
  expect(link.textContent).toBe('Chapter');
  expect(link.attributes.length).toBe(0);
  expect(local.querySelector('use')!.getAttributeNS('http://www.w3.org/1999/xlink', 'href')).toBe('#mark');
  expect(local.querySelectorAll('use')[1].hasAttribute('href')).toBe(false);
  expect(local.querySelector('svg image')!.getAttribute('href')).toMatch(/^data:image\/png/);
  expect(local.querySelector('mi')!.hasAttribute('href')).toBe(false);
  expect(local.querySelector('form')!.hasAttribute('action')).toBe(false);
  expect(local.querySelector('button')!.hasAttribute('formaction')).toBe(false);
  expect(local.querySelector('animate, template')).toBeNull();

  rerender(<TextOutput text={source} mime="text/html" />);
  expect(doc().querySelector('svg a')!.getAttributeNS('http://www.w3.org/1999/xlink', 'href'))
    .toBe('https://example.invalid/chapter');
});
