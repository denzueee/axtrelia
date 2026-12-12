-- A workflow's `definition` is its draft. A version is a copy of the draft kept as it was, and
-- never changed; numbers count up per workflow. A deployment puts one version to work in one
-- environment. A run uses the version that is active there, so editing the draft changes
-- nothing that runs.
CREATE TABLE workflow_versions (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  workflow_id     uuid        NOT NULL,
  number          integer     NOT NULL CHECK (number >= 1),
  definition      jsonb       NOT NULL,
  note            text        NOT NULL DEFAULT '' CHECK (length(note) <= 200),
  created_by      uuid,
  created_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  UNIQUE (organization_id, workflow_id, number),
  FOREIGN KEY (organization_id, workflow_id)
    REFERENCES workflows (organization_id, id) ON DELETE CASCADE
);

-- pending_approval: asked for production, waiting for a second person.
-- active: what runs in the environment now. superseded: replaced by a later one.
-- rejected: refused by the approver. rolled_back: taken out of service by a rollback; the
-- version it replaced is deployed again as a new row that names this one in `rollback_of`.
CREATE TABLE deployments (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  environment_id  uuid        NOT NULL,
  workflow_id     uuid        NOT NULL,
  version_id      uuid        NOT NULL,
  status          text        NOT NULL
                  CHECK (status IN ('pending_approval', 'active', 'superseded', 'rejected', 'rolled_back')),
  requested_by    uuid,
  decided_by      uuid,
  note            text        NOT NULL DEFAULT '' CHECK (length(note) <= 200),
  rollback_of     uuid,
  requested_at    timestamptz NOT NULL DEFAULT now(),
  decided_at      timestamptz,
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, workflow_id)
    REFERENCES workflows (organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, version_id)
    REFERENCES workflow_versions (organization_id, id) ON DELETE CASCADE
);
-- One version at a time runs in an environment, and one request waits for approval.
CREATE UNIQUE INDEX deployments_one_active
  ON deployments (organization_id, environment_id, workflow_id) WHERE status = 'active';
CREATE UNIQUE INDEX deployments_one_pending
  ON deployments (organization_id, environment_id, workflow_id) WHERE status = 'pending_approval';
CREATE INDEX deployments_recent ON deployments (organization_id, environment_id, requested_at DESC);

-- The version a run used, for the person reading it. Empty for a run of the draft.
ALTER TABLE executions ADD COLUMN version_number integer CHECK (version_number >= 1);

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['workflow_versions', 'deployments'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

GRANT SELECT, INSERT ON workflow_versions TO axtrelia_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON deployments TO axtrelia_app;
