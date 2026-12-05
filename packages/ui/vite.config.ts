import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig(({ mode }) => ({
  plugins: [react()],
  server: { port: 5173, strictPort: true },
  build: {
    outDir: mode === 'web' ? 'dist-web' : 'dist',
    target: mode === 'web' ? 'es2020' : 'safari15'
  }
}))
