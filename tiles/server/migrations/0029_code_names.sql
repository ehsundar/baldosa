-- Code names (ADR-0038): the store's grant types for this app are `tiles.*` (they were `baldosa.*`).
UPDATE pass_grant_rejections SET grant_type = 'tiles.' || substr(grant_type, length('baldosa.') + 1)
WHERE grant_type LIKE 'baldosa.%';
