#!/bin/sh
# Creates the least-privileged application role (no SUPERUSER, no BYPASSRLS)
# so PostgreSQL row-level security applies. Runs once on first start.
# The password is passed as a psql variable (:'pw'), never interpolated into SQL.
set -eu
: "${APP_DB_PASSWORD:?APP_DB_PASSWORD must be set}"
psql -v ON_ERROR_STOP=1 -v pw="$APP_DB_PASSWORD" --username "$POSTGRES_USER" --dbname postgres <<'SQL'
CREATE ROLE systemowl_app LOGIN NOSUPERUSER NOBYPASSRLS NOCREATEROLE NOCREATEDB;
ALTER ROLE systemowl_app PASSWORD :'pw';
CREATE DATABASE systemowl OWNER systemowl_app;
SQL
psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname systemowl <<'SQL'
CREATE EXTENSION IF NOT EXISTS vector;
GRANT ALL ON SCHEMA public TO systemowl_app;
SQL
