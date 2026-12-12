-- Local development only (infra/docker-compose.dev.yml): the identity service's, Finexito's, the CMS's, the store's and the bus crate's roles and
-- databases next to Baldosa's, as on the production host (ADR-0018). Runs on a fresh volume; for an
-- existing volume run `just dev-dbs` (safe to repeat). These credentials are not secrets and are never
-- used elsewhere. CREATEDB lets `sqlx::test` create a database per test.
SELECT 'CREATE ROLE identity LOGIN CREATEDB PASSWORD ''identity'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'identity') \gexec
SELECT 'CREATE DATABASE identity OWNER identity'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'identity') \gexec
SELECT 'CREATE ROLE finexito LOGIN CREATEDB PASSWORD ''finexito'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'finexito') \gexec
SELECT 'CREATE DATABASE finexito OWNER finexito'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'finexito') \gexec
SELECT 'CREATE ROLE cms LOGIN CREATEDB PASSWORD ''cms'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'cms') \gexec
SELECT 'CREATE DATABASE cms OWNER cms'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'cms') \gexec
SELECT 'CREATE ROLE store LOGIN CREATEDB PASSWORD ''store'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'store') \gexec
SELECT 'CREATE DATABASE store OWNER store'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'store') \gexec
-- The bus crate's own database (bus/, docs/21-bus.md): its offline query cache is prepared against it and
-- its tests create a database per test from it. No app uses it at run time.
SELECT 'CREATE ROLE bus LOGIN CREATEDB PASSWORD ''bus'''
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'bus') \gexec
SELECT 'CREATE DATABASE bus OWNER bus'
WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = 'bus') \gexec
