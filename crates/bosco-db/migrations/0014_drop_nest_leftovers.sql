-- The Nest backend is gone: drop its pg-boss job queue and Drizzle's migration journal.
DROP SCHEMA IF EXISTS pgboss CASCADE;
DROP TABLE IF EXISTS drizzle.__drizzle_migrations;
-- No CASCADE: anything else living in the drizzle schema fails the migration loudly.
DROP SCHEMA IF EXISTS drizzle;
