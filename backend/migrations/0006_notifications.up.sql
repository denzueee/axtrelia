-- One row per message sent through a notification channel, which is a connection of a messaging
-- provider. A message is kept until its channel or its environment is removed. The key is
-- stable across the attempts of one send, so a retry updates the row instead of adding one.
CREATE TABLE deliveries (
  id                  uuid PRIMARY KEY,
  organization_id     uuid        NOT NULL REFERENCES organizations(id),
  environment_id      uuid        NOT NULL,
  connection_id       uuid        NOT NULL,
  -- Set for a message a run sent; empty for a test message.
  execution_id        uuid,
  node_id             text        CHECK (length(node_id) BETWEEN 1 AND 32),
  kind                text        NOT NULL CHECK (kind IN ('workflow', 'test')),
  text                text        NOT NULL CHECK (length(text) BETWEEN 1 AND 4000),
  -- accepted: handed to the provider and not answered yet (or the sender died meanwhile);
  -- sent: the provider took it; failed: it did not, see the error. A provider that cannot say
  -- whether a message arrived never reports it as delivered, so there is no such state.
  state               text        NOT NULL CHECK (state IN ('accepted', 'sent', 'failed')),
  attempt             integer     NOT NULL DEFAULT 1 CHECK (attempt >= 1),
  provider_message_id text        CHECK (length(provider_message_id) <= 200),
  error_class         text,
  error_message       text,
  idempotency_key     text        NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 200),
  created_at          timestamptz NOT NULL DEFAULT now(),
  updated_at          timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  UNIQUE (organization_id, environment_id, idempotency_key),
  FOREIGN KEY (organization_id, environment_id)
    REFERENCES environments (organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, connection_id)
    REFERENCES connections (organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, execution_id)
    REFERENCES executions (organization_id, id) ON DELETE CASCADE
);
CREATE INDEX deliveries_recent ON deliveries (organization_id, environment_id, created_at DESC);

ALTER TABLE deliveries ENABLE ROW LEVEL SECURITY;
ALTER TABLE deliveries FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON deliveries
  USING      (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid)
  WITH CHECK (organization_id = NULLIF(current_setting('app.organization_id', true), '')::uuid);

GRANT SELECT, INSERT, UPDATE, DELETE ON deliveries TO axtrelia_app;
