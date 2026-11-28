import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// In dev, Vite serves the frontend and proxies API calls to the NestJS app.
// In production, the API serves the built frontend: VITE_API_BASE_URL stays
// empty and the calls stay same-origin.
const API = 'http://localhost:3000';

export default defineConfig({
  plugins: [react()],
  server: {
    proxy: {
      '/api': {
        target: API,
        changeOrigin: true,
        // Local mode accepts only the API's own origin: a page this dev server serves on loopback
        // speaks as the API's origin; any other page keeps its Origin and stays refused.
        configure: (proxy) => {
          proxy.on('proxyReq', (proxyRequest, request) => {
            const host = request.headers.host ?? '';
            const loopback = /^(localhost|127\.0\.0\.1|\[::1\]):\d+$/.test(host);
            if (loopback && request.headers.origin === `http://${host}`) {
              proxyRequest.setHeader('origin', API);
            }
          });
        },
      },
    },
  },
});
