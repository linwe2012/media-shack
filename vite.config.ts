import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { parse } from 'svelte/compiler';

export default defineConfig({
  root: 'ui',
  base: './',
  plugins: [
    {
      name: 'require-svelte-runes',
      enforce: 'pre',
      transform(source, id) {
        if (!id.endsWith('.svelte')) return;
        // Component options override the settings in svelte.config.js.
        if (parse(source, { filename: id, modern: true }).options?.runes === false) {
          this.error('Media Shack requires Runes Mode in every Svelte component.');
        }
      }
    },
    svelte()
  ],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    chunkSizeWarningLimit: 1200
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    fs: { allow: ['..'] }
  }
});
