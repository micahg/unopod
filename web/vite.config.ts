import react from '@vitejs/plugin-react'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [react()],
  test: {
    // A pretend browser.
    environment: 'jsdom',
    restoreMocks: true,
    unstubGlobals: true,
    coverage: { include: ['src/**'], exclude: ['src/**/*.test.*'] },
  },
  server: {
    // Auth0 is configured for this exact address.
    port: 5173,
    strictPort: true,
    // In development the backend runs separately.
    proxy: { '/v1': 'http://localhost:8787' },
  },
})
