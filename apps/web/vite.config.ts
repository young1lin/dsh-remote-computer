import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The Hub embeds dist/ at compile time (crates/hub/build.rs) and serves it from its own origin,
// so the base is the root. The CSP the Hub sends allows external scripts and stylesheets only:
// keep index.html free of inline <script> and <style>.
export default defineConfig({
  plugins: [react()],
  base: '/',
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
    target: 'es2022',
  },
  server: {
    // `pnpm dev` serves the app on Vite's port and relays the Hub API to the local Hub.
    proxy: { '/api': 'http://127.0.0.1:50590' },
  },
});
