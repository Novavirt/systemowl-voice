-- Executed once by the postgres image on first start (as the bootstrap superuser).
-- Creates the least-privileged application role. The app role owns its
-- database objects but is NOT a superuser and does NOT have BYPASSRLS, so
-- FORCE ROW LEVEL SECURITY applies to it.
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'systemowl_app') THEN
        CREATE ROLE systemowl_app LOGIN PASSWORD 'systemowl_app_dev_password' NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB;
    END IF;
END $$;
CREATE DATABASE systemowl OWNER systemowl_app;
\connect systemowl
CREATE EXTENSION IF NOT EXISTS vector;
GRANT ALL ON SCHEMA public TO systemowl_app;
-- Test database for integration tests.
CREATE DATABASE systemowl_test OWNER systemowl_app;
\connect systemowl_test
CREATE EXTENSION IF NOT EXISTS vector;
GRANT ALL ON SCHEMA public TO systemowl_app;
