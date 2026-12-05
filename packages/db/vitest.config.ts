import { defineConfig } from 'vitest/config';

// Unit tests only: they run without a database. The queries are tested in Rust (crates/bosco-db)
// and through the API integration suite (apps/api), on a real database.
export default defineConfig({
  test: {
    environment: 'node',
    include: ['test/**/*.test.ts'],
  },
});
