import { defineConfig } from 'vitest/config';

// Unit tests only: they read committed files (openapi.json, module journals), no server and no
// database. The integration suite is vitest.integration.config.ts, run by scripts/blackbox.mjs.
export default defineConfig({
  test: {
    environment: 'node',
    include: ['test/**/*.test.ts'],
    exclude: ['test/**/*.integration.test.ts', 'test/**/*.e2e.test.ts'],
  },
});
