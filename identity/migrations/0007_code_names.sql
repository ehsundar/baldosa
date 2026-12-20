-- Code names (ADR-0038): Baldosa's app id is `tiles` and Finexito's is `todos`, so their roles and the
-- app ids stored with sessions, sign-ins and people follow. Permissions live in the configuration.
UPDATE user_roles SET role = 'tiles.' || substr(role, length('baldosa.') + 1) WHERE role LIKE 'baldosa.%';
UPDATE user_roles SET role = 'todos.' || substr(role, length('finexito.') + 1) WHERE role LIKE 'finexito.%';

UPDATE sessions       SET app_id = 'tiles' WHERE app_id = 'baldosa';
UPDATE sessions       SET app_id = 'todos' WHERE app_id = 'finexito';
UPDATE login_flows    SET app_id = 'tiles' WHERE app_id = 'baldosa';
UPDATE login_flows    SET app_id = 'todos' WHERE app_id = 'finexito';
UPDATE auth_codes     SET app_id = 'tiles' WHERE app_id = 'baldosa';
UPDATE auth_codes     SET app_id = 'todos' WHERE app_id = 'finexito';
UPDATE sign_in_events SET app_id = 'tiles' WHERE app_id = 'baldosa';
UPDATE sign_in_events SET app_id = 'todos' WHERE app_id = 'finexito';
UPDATE users SET created_by_app = 'tiles' WHERE created_by_app = 'baldosa';
UPDATE users SET created_by_app = 'todos' WHERE created_by_app = 'finexito';
