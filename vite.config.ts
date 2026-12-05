import { defineConfig } from 'vite';
export default defineConfig({
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // Rust executables can be locked during compilation on Windows.
    watch: { ignored: ['**/src-tauri/**', '**/releases/**', '**/test-results/**', '**/docs/screenshots/**'] },
  },
  build: { target: 'es2022' },
});
