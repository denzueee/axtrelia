-- Workflows are defined once per project. An execution is one run of a workflow in one
-- environment; it keeps a copy of the definition it started with, so editing a workflow never
-- changes a run in progress.
CREATE TABLE workflows (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  project_id      uuid        NOT NULL,
  name            text        NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
  description     text        NOT NULL DEFAULT '' CHECK (length(description) <= 500),
  definition      jsonb       NOT NULL,
  created_at      timestamptz NOT NULL DEFAULT now(),
  updated_at      timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, project_id, name),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, project_id)
    REFERENCES projects (organization_id, id) ON DELETE CASCADE
);

-- `lease_until` and `claimed_by` say which worker is driving a running execution. A worker that
-- dies stops renewing the lease, and the execution is picked up again where it stopped.
CREATE TABLE executions (
  id              uuid PRIMARY KEY,
  organization_id uuid        NOT NULL REFERENCES organizations(id),
  environment_id  uuid        NOT NULL,
  workflow_id     uuid        NOT NULL,
  definition      jsonb       NOT NULL,
  input           jsonb       NOT NULL DEFAULT '{}',
  status          text        NOT NULL CHECK (status IN ('running', 'succeeded', 'failed')),
  -- The same key starts the same execution once: a delivery that arrives twice is one run.
  idempotency_key text        CHECK (length(idempotency_key) BETWEEN 1 AND 200),
  error_class     text,
  error_message   text,
  started_at      timestamptz NOT NULL DEFAULT now(),
  finished_at     timestamptz,
  lease_until     timestamptz NOT NULL DEFAULT now(),
  claimed_by      uuid,
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, workflow_id)
    REFERENCES workflows (organization_id, id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX executions_idempotency
  ON executions (organization_id, environment_id, workflow_id, idempotency_key) WHERE idempotency_key IS NOT NULL;
CREATE INDEX executions_recent ON executions (organization_id, workflow_id, started_at DESC);
CREATE INDEX executions_running ON executions (lease_until) WHERE status = 'running';

-- One row per node that ran. A step that succeeded is never run again; one found `running`
-- after a crash is run again with the same idempotency key.
CREATE TABLE execution_steps (
  organization_id uuid        NOT NULL,
  execution_id    uuid        NOT NULL,
  node_id         text        NOT NULL CHECK (length(node_id) BETWEEN 1 AND 32),
  status          text        NOT NULL CHECK (status IN ('running', 'succeeded', 'failed')),
  attempt         integer     NOT NULL CHECK (attempt >= 1),
  input           jsonb,
  output          jsonb,
  error_class     text,
  error_message   text,
  started_at      timestamptz NOT NULL DEFAULT now(),
  finished_at     timestamptz,
  PRIMARY KEY (execution_id, node_id),
  FOREIGN KEY (organization_id, execution_id)
    REFERENCES executions (organization_id, id) ON DELETE CASCADE
);

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['workflows', 'executions', 'execution_steps'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format($p$CREATE POLICY tenant_isolation ON %I
      USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
      WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)$p$, t);
  END LOOP;
END
$$;

-- The runtime that looks for unfinished runs reads executions of every organization, to learn
-- which organization to work for. It can read, never write, and only this table.
CREATE POLICY dispatcher_scan ON executions FOR SELECT
  USING (current_setting('app.scope', true) = 'dispatcher');

GRANT SELECT, INSERT, UPDATE, DELETE ON workflows, executions, execution_steps TO axtrelia_app;
