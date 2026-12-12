-- The registry of what is monitored: an asset is a machine or system, a data point is one thing
-- read from it through a connection. Both belong to an environment, like connections, so staging
-- and production have separate registries and a grant for one does not reach the other.
CREATE TABLE assets (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  environment_id  uuid        NOT NULL,
  name            text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  description     text        NOT NULL DEFAULT '' CHECK (length(description) <= 500),
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, environment_id, name),
  UNIQUE (organization_id, environment_id, id),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE
);

-- A data point says which read operation of a connection gives its value. The operation and its
-- input are checked against the connector's manifest before they are stored.
ALTER TABLE connections ADD UNIQUE (organization_id, environment_id, id);

CREATE TABLE data_points (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  environment_id  uuid        NOT NULL,
  asset_id        uuid        NOT NULL,
  connection_id   uuid        NOT NULL,
  name            text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  unit            text        NOT NULL DEFAULT '' CHECK (length(unit) <= 20),
  operation       text        NOT NULL CHECK (length(operation) BETWEEN 1 AND 64),
  input           jsonb       NOT NULL,
  -- JSON pointer to the reading inside the operation's output; empty means the whole output.
  value_path      text        NOT NULL DEFAULT '' CHECK (length(value_path) <= 200),
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, asset_id, name),
  -- Both parents are in the same organization and the same environment, or the row is refused.
  FOREIGN KEY (organization_id, environment_id, asset_id)
    REFERENCES assets (organization_id, environment_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, environment_id, connection_id)
    -- RESTRICT keeps a connection that points read through. PostgreSQL checks it while the
    -- cascade from an environment runs, so removing an environment must delete its data points
    -- first, in an earlier statement (a test pins this).
    REFERENCES connections (organization_id, environment_id, id) ON DELETE RESTRICT
);
CREATE INDEX data_points_connection ON data_points (organization_id, connection_id);

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['assets', 'data_points'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

GRANT SELECT, INSERT, UPDATE, DELETE ON assets, data_points TO axtrelia_app;
