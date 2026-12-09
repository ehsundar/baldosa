-- What admins did on the admin site's Platform section (ADR-0024): suspending, restoring, signing out
-- and granting or revoking roles. Rows outlive the people in them (ids become NULL); `subject_email`
-- keeps who it was about. The CLI (`identity grant` …) is the operator's tool and is not recorded here.
CREATE TABLE admin_audit (
    id            bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at            timestamptz NOT NULL DEFAULT now(),
    actor_id      uuid        REFERENCES users (id) ON DELETE SET NULL,
    actor_email   text        NOT NULL,
    action        text        NOT NULL,
    subject_id    uuid        REFERENCES users (id) ON DELETE SET NULL,
    subject_email text        NOT NULL,
    detail        text        NOT NULL DEFAULT ''
);

CREATE INDEX admin_audit_at_idx ON admin_audit (at);
CREATE INDEX admin_audit_subject_id_at_idx ON admin_audit (subject_id, at);
