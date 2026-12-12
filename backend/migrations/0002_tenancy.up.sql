-- Identity, membership and the resource hierarchy.
--
-- Three transaction-local settings drive row-level security, all set by the server:
--   app.subject          the verified OIDC subject of the caller (set by the auth layer)
--   app.user_id          the user row resolved from that subject
--   app.organization_id  the organization the caller is working in, set only after a
--                        membership in it was proven
-- users and memberships must not reference each other in their policies (PostgreSQL rejects
-- recursive policies), so memberships is keyed on app.user_id, not on a lookup in users.
-- An unset or empty setting yields NULL, so no row matches (fail closed).

CREATE TABLE users (
  id            uuid PRIMARY KEY,
  subject       text        NOT NULL UNIQUE CHECK (length(subject) BETWEEN 1 AND 255),
  display_name  text        NOT NULL CHECK (length(display_name) BETWEEN 1 AND 200),
  created_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE memberships (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  user_id          uuid        NOT NULL REFERENCES users(id),
  status           text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
  created_at       timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, user_id),
  UNIQUE (organization_id, id)
);
CREATE INDEX memberships_user ON memberships (user_id);

-- Default roles are defined in code (authz::roles); a binding stores the role name.
CREATE TABLE role_bindings (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  membership_id    uuid        NOT NULL,
  role_name        text        NOT NULL CHECK (length(role_name) BETWEEN 1 AND 100),
  scope_type       text        NOT NULL CHECK (scope_type IN ('organization', 'workspace', 'project', 'environment')),
  scope_id         uuid        NOT NULL,
  expires_at       timestamptz,
  created_by       uuid        REFERENCES users(id),
  created_at       timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (organization_id, membership_id) REFERENCES memberships (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX role_bindings_membership ON role_bindings (organization_id, membership_id);

CREATE TABLE workspaces (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  name             text        NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  created_at       timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, name),
  UNIQUE (organization_id, id)
);

CREATE TABLE projects (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  workspace_id     uuid        NOT NULL,
  name             text        NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  created_at       timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, workspace_id, name),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, workspace_id) REFERENCES workspaces (organization_id, id) ON DELETE CASCADE
);

CREATE TABLE environments (
  id               uuid PRIMARY KEY,
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  project_id       uuid        NOT NULL,
  name             text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  kind             text        NOT NULL CHECK (kind IN ('development', 'staging', 'production')),
  created_at       timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, project_id, name),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, project_id) REFERENCES projects (organization_id, id) ON DELETE CASCADE
);

-- Tenant tables: rows belong to the organization in app.organization_id.
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['role_bindings', 'workspaces', 'projects', 'environments'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

-- users: a caller sees its own row, and the users who are members of the current organization.
-- Rows can only be created for the caller's own subject.
ALTER TABLE users ENABLE ROW LEVEL SECURITY;
ALTER TABLE users FORCE ROW LEVEL SECURITY;
CREATE POLICY identity_and_membership ON users
  USING (
    subject = NULLIF(current_setting('app.subject', true), '')
    OR id IN (
      SELECT user_id FROM memberships
       WHERE organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid
    )
  )
  WITH CHECK (subject = NULLIF(current_setting('app.subject', true), ''));

-- memberships: a caller sees its own memberships in every organization, and all memberships of
-- the current organization. Rows can only be written inside the current organization.
ALTER TABLE memberships ENABLE ROW LEVEL SECURITY;
ALTER TABLE memberships FORCE ROW LEVEL SECURITY;
CREATE POLICY read_own_and_organization ON memberships FOR SELECT
  USING (
    organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid
    OR user_id = NULLIF(current_setting('app.user_id', true), '')::uuid
  );
CREATE POLICY add_in_organization ON memberships FOR INSERT
  WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid);
-- A caller can never change its own membership (for example reactivate itself).
CREATE POLICY change_others_in_organization ON memberships FOR UPDATE
  USING (
    organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid
    AND user_id IS DISTINCT FROM NULLIF(current_setting('app.user_id', true), '')::uuid
  )
  WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid);
GRANT SELECT, INSERT, UPDATE ON users TO axtrelia_app;
GRANT SELECT, INSERT, UPDATE ON memberships TO axtrelia_app;
GRANT SELECT, INSERT, DELETE ON role_bindings TO axtrelia_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON workspaces, projects, environments TO axtrelia_app;
