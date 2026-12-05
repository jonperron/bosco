# Files

- [Behaviour baseline](behaviour-baseline.md) - The committed outputs that pin what the backend does (OpenAPI contract, schema dump of a fresh install, GDPR export of a demo person), how CI catches drift, and how to regenerate them after an intended change.
- [Black-box API tests](black-box-api-tests.md) - The API integration suite in apps/api/test runs over HTTP against the Rust bosco-api binary on a throwaway database; how scripts/blackbox.mjs builds and starts it with the standalone stub issuer, what the suite needs, and how to run it.
- [Development workflow, CI and releases](development.md) - The local quality gate, the GitHub Actions CI jobs (quality checks, Rust checks, fuzzing, the sqlx cache, PostgreSQL integration tests, the Playwright end-to-end smoke test and the Docker compose smoke test), coverage floors, and how release-please turns Conventional Commits into versions.
