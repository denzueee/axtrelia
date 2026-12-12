-- An edge runtime runs inside a site's network, dials out, and reports what it reads. A runtime
-- belongs to one environment. It is created waiting (`pending`) with a one-time enrolment
-- token, of which only the hash is kept; enrolling stores the public half of the key pair the
-- runtime made on its own device and clears the token. `revoked` is final.
CREATE TABLE runtimes (
  id                   uuid PRIMARY KEY,
  organization_id      uuid        NOT NULL REFERENCES organizations(id),
  environment_id       uuid        NOT NULL,
  name                 text        NOT NULL CHECK (length(name) BETWEEN 1 AND 60),
  poll_seconds         integer     NOT NULL DEFAULT 30 CHECK (poll_seconds BETWEEN 5 AND 3600),
  status               text        NOT NULL CHECK (status IN ('pending', 'active', 'revoked')),
  enrolment_hash       bytea,
  enrolment_expires_at timestamptz,
  public_key           bytea       CHECK (length(public_key) = 32),
  enrolled_at          timestamptz,
  last_seen_at         timestamptz,
  -- What the runtime last said it is running and holding, for the person looking at it.
  bundle_sequence      bigint,
  buffered             integer     NOT NULL DEFAULT 0 CHECK (buffered >= 0),
  dropped              integer     NOT NULL DEFAULT 0 CHECK (dropped >= 0),
  created_by           uuid,
  created_at           timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  UNIQUE (organization_id, environment_id, name),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE
);

-- What a runtime read. `key` is the idempotency key it made for the reading, so a batch sent
-- twice (after an outage, say) is stored once.
CREATE TABLE runtime_readings (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  runtime_id      uuid        NOT NULL,
  data_point      text        NOT NULL CHECK (length(data_point) BETWEEN 1 AND 200),
  key             text        NOT NULL CHECK (length(key) BETWEEN 1 AND 200),
  occurred_at     timestamptz NOT NULL,
  value           jsonb       NOT NULL,
  received_at     timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, runtime_id, key),
  FOREIGN KEY (organization_id, runtime_id)
    REFERENCES runtimes (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX runtime_readings_recent
  ON runtime_readings (organization_id, runtime_id, occurred_at DESC);

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['runtimes', 'runtime_readings'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

GRANT SELECT, INSERT, UPDATE, DELETE ON runtimes TO axtrelia_app;
GRANT SELECT, INSERT, DELETE ON runtime_readings TO axtrelia_app;
