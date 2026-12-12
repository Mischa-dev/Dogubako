// The standalone edition must never contact another server. The policy is
// enforced twice: a <meta> tag covers the page and its previews, and `_headers`
// (Cloudflare Pages, Netlify) also covers the workers, which ignore the page's
// meta tag. Hosts without `_headers` support should send the same header.
import type { Plugin } from 'vite';

export const browserPolicy = [
  "default-src 'self'",
  // Engines are WebAssembly modules compiled in workers.
  "script-src 'self' 'wasm-unsafe-eval'",
  "worker-src 'self' blob:",
  // React sets style attributes on progress bars and previews.
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' blob: data:",
  "media-src 'self' blob: data:",
  "font-src 'self' data:",
  "connect-src 'self' blob: data:",
  "frame-src 'self' blob: data:",
  "object-src 'none'",
  "base-uri 'self'",
  "form-action 'none'",
].join('; ');

const manifest = {
  name: 'Dogubako',
  short_name: 'Dogubako',
  description: 'File, media and document tools that run in this browser. Files never leave your device.',
  start_url: './',
  scope: './',
  display: 'standalone',
  background_color: '#151412',
  theme_color: '#151412',
  icons: [
    { src: 'icon-192.png', sizes: '192x192', type: 'image/png', purpose: 'any maskable' },
    { src: 'icon-512.png', sizes: '512x512', type: 'image/png', purpose: 'any maskable' },
    { src: 'favicon.svg', sizes: 'any', type: 'image/svg+xml' },
  ],
};

export function browserShellPlugin(): Plugin {
  return {
    name: 'dogubako-browser-shell',
    apply: (_config, env) => env.mode === 'browser',
    transformIndexHtml() {
      return [
        { tag: 'meta', attrs: { 'http-equiv': 'Content-Security-Policy', content: browserPolicy }, injectTo: 'head-prepend' },
        { tag: 'link', attrs: { rel: 'manifest', href: './manifest.webmanifest' }, injectTo: 'head' },
      ];
    },
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'manifest.webmanifest', source: JSON.stringify(manifest, null, 2) + '\n' });
      this.emitFile({ type: 'asset', fileName: '_headers', source: `/*\n  Content-Security-Policy: ${browserPolicy}\n  X-Content-Type-Options: nosniff\n  Referrer-Policy: no-referrer\n` });
    },
  };
}
