-- A connection belongs to one environment, so production credentials are separate records
-- that a developer limited to non-production cannot touch.
CREATE TABLE connections (
  id                 uuid PRIMARY KEY,
  organization_id    uuid        NOT NULL REFERENCES organizations(id),
  environment_id     uuid        NOT NULL,
  connector_id       text        NOT NULL CHECK (length(connector_id) BETWEEN 2 AND 64),
  connector_version  text        NOT NULL,
  name               text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  -- Validated against the manifest before it is stored. Never holds a secret.
  config             jsonb       NOT NULL,
  -- Whether changes may be sent to the target. Devices stay read-only regardless.
  writes             boolean     NOT NULL DEFAULT false,
  -- Counts the times credentials were set, so a secret's version is never used twice.
  credentials_version integer    NOT NULL DEFAULT 0,
  created_at         timestamptz NOT NULL DEFAULT now(),
  updated_at         timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, environment_id, name),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE
);

-- Encrypted credentials. The columns are what the `secrets` crate needs to open a value and
-- nothing in them is secret on its own.
CREATE TABLE connection_secrets (
  organization_id  uuid        NOT NULL REFERENCES organizations(id),
  connection_id    uuid        NOT NULL,
  name             text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  version          integer     NOT NULL CHECK (version > 0),
  ciphertext       bytea       NOT NULL,
  wrapped_key      bytea       NOT NULL,
  key_id           text        NOT NULL,
  updated_at       timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (connection_id, name),
  FOREIGN KEY (organization_id, connection_id)
    REFERENCES connections (organization_id, id) ON DELETE CASCADE
);

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['connections', 'connection_secrets'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

GRANT SELECT, INSERT, UPDATE, DELETE ON connections, connection_secrets TO axtrelia_app;
