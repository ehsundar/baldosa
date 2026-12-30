-- A session that carries only the roles everybody has, whatever roles its person was given: one that began with
-- an email (ADR-0069: who reads an admin's mailbox is not an admin), and one that an app opened on a device.
ALTER TABLE sessions   ADD COLUMN everyday boolean NOT NULL DEFAULT false;
ALTER TABLE auth_codes ADD COLUMN everyday boolean NOT NULL DEFAULT false;
