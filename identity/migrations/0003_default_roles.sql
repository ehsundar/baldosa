-- Permissions (ADR-0023): customer-facing actions need permissions too, granted by the `member` role
-- that every new user gets (`default_roles`). Users from before get it here.
INSERT INTO user_roles (user_id, role, granted_by)
SELECT id, 'member', 'migration 0003' FROM users
ON CONFLICT (user_id, role) DO NOTHING;
