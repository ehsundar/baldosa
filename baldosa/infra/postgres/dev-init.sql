-- Local development only (infra/docker-compose.dev.yml): the identity service's role and database next
-- to Baldosa's, as on the production host (ADR-0018). Runs once, on a fresh volume; for an existing
-- volume run `just identity-db`. These credentials are not secrets and are never used elsewhere.
CREATE ROLE identity LOGIN PASSWORD 'identity';
CREATE DATABASE identity OWNER identity;
