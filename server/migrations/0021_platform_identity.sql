-- Sign-in moves to the platform identity service (ADR-0016, docs/07-auth.md): users.id is now the
-- platform user id the gateway sends as X-Auth-User-Id, and sessions live in the identity service.
-- Baldosa keeps its own profile (display name, role, status) and everything it owns per user.

DROP TABLE sessions;
DROP TABLE auth_nonces;
ALTER TABLE users DROP COLUMN google_sub;
