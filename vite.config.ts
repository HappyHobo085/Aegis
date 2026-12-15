import { defineConfig } from 'vite';
import { resolve } from 'node:path';
import { reactPlugins } from './vite.shared';

export default defineConfig(async () => {
  const analyzePlugins = process.env.ANALYZE
    ? [
        (await import('rollup-plugin-visualizer')).visualizer({
          filename: 'dist/bundle-analysis.html',
          gzipSize: true,
          brotliSize: false,
        }),
      ]
    : [];

  return {
    root: resolve(__dirname, 'src'),
    plugins: [...reactPlugins(), ...analyzePlugins],
    clearScreen: false,
    build: {
      outDir: resolve(__dirname, 'dist'),
      emptyOutDir: true,
      rollupOptions: {
        input: {
          index: resolve(__dirname, 'src/index.html'),
          popover: resolve(__dirname, 'src/popover.html'),
        },
      },
    },
    server: { port: Number(process.env.VITE_DEV_PORT) || 5174, strictPort: true },
  };
});
