# Files

- [Behaviour baseline](behaviour-baseline.md) - The committed outputs that pin what the backend does (OpenAPI contract, schema dump of a fresh install, GDPR export of a demo person), how CI catches drift, and how to regenerate them after an intended change.
- [Black-box API tests (URL mode)](black-box-api-tests.md) - The API integration suite runs in process (createApp and supertest) or, with BOSCO_API_URL set, over HTTP against a separately started server sharing its Postgres database; how to run each mode, the standalone stub issuer and the test-only BOSCO_TEST_OIDC_ISSUER override, and what URL mode skips.
- [Development workflow, CI and releases](development.md) - The local quality gate, the GitHub Actions CI jobs (quality checks, Rust checks, fuzzing, the sqlx cache, PostgreSQL integration tests, the Playwright end-to-end smoke test and the Docker compose smoke test), coverage floors, and how release-please turns Conventional Commits into versions.
