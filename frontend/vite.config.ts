import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// Dev: the Rust backend runs on 18080; the build is served by the backend itself.
const backend = 'http://127.0.0.1:18080'

export default defineConfig({
  plugins: [react()],
  server: { proxy: { '/api': backend, '/v1': backend, '/ollama': backend } },
  build: { outDir: 'dist', sourcemap: false },
})
