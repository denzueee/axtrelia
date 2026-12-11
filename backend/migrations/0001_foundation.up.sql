-- Role the application connects as (through a login role that is a member of it).
-- It is not a superuser and not the table owner, so row-level security always applies.
DO $$
BEGIN
  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'axtrelia_app') THEN
    CREATE ROLE axtrelia_app NOLOGIN;
  END IF;
END
$$;

CREATE TABLE organizations (
  id          uuid PRIMARY KEY,
  account_id  uuid        NOT NULL,
  name        text        NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  created_at  timestamptz NOT NULL DEFAULT now()
);

-- An unset or empty setting yields NULL, so no row matches (fail closed).
ALTER TABLE organizations ENABLE ROW LEVEL SECURITY;
ALTER TABLE organizations FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON organizations
  USING      (id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
  WITH CHECK (id = NULLIF(current_setting('app.organization_id', true), '')::uuid);

CREATE TABLE audit_log (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  at               timestamptz NOT NULL DEFAULT now(),
  actor_type       text        NOT NULL,
  actor_id         uuid,
  action           text        NOT NULL,
  resource_type    text,
  resource_id      uuid,
  outcome          text        NOT NULL,
  request_id       text,
  detail           jsonb
);
CREATE INDEX audit_log_org_at ON audit_log (organization_id, at DESC);

ALTER TABLE audit_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_log FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON audit_log
  USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
  WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid);

-- Organizations can be created and read; the audit log is append-only for the app.
GRANT SELECT, INSERT, UPDATE ON organizations TO axtrelia_app;
GRANT SELECT, INSERT ON audit_log TO axtrelia_app;