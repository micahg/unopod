import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [react()],
  server: {
    // Auth0 is configured for this exact address.
    port: 5173,
    strictPort: true,
    // In development the backend runs separately.
    proxy: { '/v1': 'http://localhost:8787' },
  },
})
