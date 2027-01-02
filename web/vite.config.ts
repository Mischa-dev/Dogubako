import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import { browserLicensePlugin } from './scripts/browserLicensePlugin';
import { offlinePlugin } from './scripts/offlinePlugin';
import { browserShellPlugin } from './scripts/browserShellPlugin';
import { splitAssetsPlugin } from './scripts/splitAssetsPlugin';

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const target = (globalThis as any).process?.env?.DOGUBAKO_API ?? 'http://127.0.0.1:8420';

export default defineConfig(({ mode }) => ({
  plugins: [react(), browserLicensePlugin(), browserShellPlugin(), splitAssetsPlugin(), offlinePlugin()],
  base: './',
  worker: { format: 'es' },
  build: {
    outDir: mode === 'browser' ? 'dist-browser' : 'dist',
    emptyOutDir: true,
    target: 'es2021',
    chunkSizeWarningLimit: 400,
  },
  server: {
    port: 5173,
    // "Make a tool" imports the agent skill from the CLI crate (one copy).
    fs: { allow: ['.', '../crates/cli/skills'] },
    proxy: {
      '/api': { target, changeOrigin: false },
      '/mcp': { target, changeOrigin: false },
    },
  },
  test: {
    environment: 'jsdom',
    globals: true,
    include: ['src/**/*.test.{ts,tsx}', 'scripts/*.test.mjs'],
  },
}));
