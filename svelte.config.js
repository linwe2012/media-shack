import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';

export default {
  preprocess: vitePreprocess(),
  compilerOptions: {
    // Enforce Svelte 5 runes semantics in every component.
    runes: true
  }
};
