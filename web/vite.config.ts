import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';
import { hostModules } from './vite/hostModules.ts';

const daemon = 'http://127.0.0.1:4711';

export default defineConfig({
  plugins: [react(), hostModules()],
  resolve: {
    alias: [
      // the licence of ELK is outside the allowed list; Mermaid falls back to dagre
      {
        find: /^elkjs\/lib\/elk\.bundled\.js$/,
        replacement: fileURLToPath(new URL('./src/features/markdown/elkStub.ts', import.meta.url)),
      },
    ],
  },
  server: {
    proxy: {
      '/api': { target: daemon, changeOrigin: false },
    },
  },
  build: {
    outDir: 'dist',
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test/setup.ts'],
    restoreMocks: true,
    unstubGlobals: true,
  },
});
