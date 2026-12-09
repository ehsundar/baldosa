-- The content service was misnamed "CRM" and is now the CMS: its roles are `cms.*`, not `crm.*` (0002 stays
-- as applied). Carry existing grants over, keeping any `cms.*` grant a user already has, then drop the old ones.
INSERT INTO user_roles (user_id, role, granted_by)
SELECT user_id, 'cms.' || substr(role, 5), granted_by FROM user_roles
WHERE role LIKE 'crm.%'
ON CONFLICT (user_id, role) DO NOTHING;

DELETE FROM user_roles WHERE role LIKE 'crm.%';
