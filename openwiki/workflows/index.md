# Files

- [Development workflow, CI and releases](development.md) - The local quality gate, the three GitHub Actions CI jobs (quality checks, PostgreSQL integration tests and the Playwright end-to-end smoke test), coverage floors, and how release-please turns Conventional Commits into versions.
- [Black-box API tests (URL mode)](black-box-api-tests.md) - The API integration suite in process or, with BOSCO_API_URL, over HTTP against a separately started server sharing its database; how to run each mode and what URL mode skips.
- [Behaviour baseline](behaviour-baseline.md) - The committed outputs that pin what the backend does (OpenAPI contract, schema dump of a fresh install, GDPR export of a demo person), how CI catches drift, and how to regenerate them after an intended change.
