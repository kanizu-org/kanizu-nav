import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { fileURLToPath, URL } from 'node:url';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  server: { host: true, port: 5183 },
  build: {
    target: 'es2022',
    // The Japanese face ships as ~120 unicode-range slices per weight; a browser fetches only the
    // few a page uses. Inlining the small ones as base64 would put them all in the stylesheet.
    assetsInlineLimit: 0,
    // three's core is ~0.7 MB minified on its own; it is isolated below so it caches independently
    chunkSizeWarningLimit: 800,
    rolldownOptions: {
      output: {
        codeSplitting: {
          // Core only: the glTF loader/exporter add-ons stay in the lazily loaded package chunks.
          groups: [{ name: 'three', test: /node_modules[\\/]three[\\/]build[\\/]/ }],
        },
      },
    },
  },
});
