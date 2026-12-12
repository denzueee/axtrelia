# 06 - Data model (MVP core)

PostgreSQL. IDs are UUIDv7 `[rec]` (time-ordered), exposed with a type prefix (`conn_...`). Every tenant table has `organization_id NOT NULL`, a foreign key to `organizations`, and an RLS policy. Soft delete only where audit needs it; otherwise real delete plus audit record.

## Entity overview

```
accounts 1─* organizations 1─* workspaces 1─* projects 1─* environments
organizations 1─* memberships *─1 users            roles 1─* role_permissions
memberships *─* roles (role_bindings: scope_type, scope_id, expires_at)
organizations 1─* connector_installs *─1 connectors(catalog)
environments 1─* connections (connector_id, config jsonb, writes)
connections 1─* connection_shares (environment_id, not built)
environments 1─* assets 1─* data_points *─1 connections (operation, input jsonb, value_path)
connection_secrets (connection_id, name, version, ciphertext, wrapped_key, key_id)
sites/buildings/floors/areas ─ assets 1─* devices 1─* data_points (connection_id, mapping jsonb)
workflows 1─* workflow_versions   deployments (environment_id, workflow_version_id, status, approvals)
projects 1─* workflows (definition jsonb; versions come with M8)
environments 1─* executions *─1 workflows;  executions 1─* execution_steps (input, output, status, attempt)
events (canonical envelope)   telemetry (partitioned)
notification_providers 1─* channels   alert_rules  alerts  incidents  deliveries
runtime_targets (kind cloud|edge, cert_fingerprint, last_seen)   audit_log (append only)
```

## Core DDL (excerpt)

```sql
CREATE TABLE organizations (
  id uuid PRIMARY KEY, account_id uuid NOT NULL, name text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE projects (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  workspace_id uuid NOT NULL REFERENCES workspaces(id),
  name text NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, workspace_id, name)
);
ALTER TABLE projects ENABLE ROW LEVEL SECURITY;
ALTER TABLE projects FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON projects
  USING (organization_id = current_setting('app.organization_id', true)::uuid);

-- connections and connection_secrets: see backend/migrations/0003_connections.up.sql
-- workflows, executions and execution_steps: see backend/migrations/0005_workflows.up.sql. A
-- run keeps a copy of its definition and a lease that says which worker drives it; `executions`
-- also has a read-only policy for the dispatcher scope that finds unfinished runs.
-- workflow_versions and deployments: see backend/migrations/0007_deployments.up.sql. A version is a
-- copy of a draft that is never changed (the role can only select and insert). A deployment says
-- which version runs in one environment: `pending_approval` (production only), `active`,
-- `superseded`, `rejected` or `rolled_back`. At most one deployment per workflow and environment
-- is active and at most one waits, both enforced by unique partial indexes. A rollback adds a new
-- active row with `rollback_of`, so while the workflow exists the history is only ever appended to (deleting a workflow or an environment takes its versions and deployments with it; the audit log keeps who requested, approved and rolled back). `executions.version_number`
-- names the version a run used; it is empty for a run of the draft.
-- deliveries: see backend/migrations/0006_notifications.up.sql. One row per message sent through
-- a channel (a connection), by a run (execution and node) or a test, in state accepted, sent or
-- failed; the idempotency key is unique per environment, so a retry updates the row.
-- assets and data_points: see backend/migrations/0004_devices.up.sql. A data point names an
-- asset and a connection of the same environment (composite foreign keys). Deleting an asset
-- deletes its data points; a connection that data points read through cannot be deleted, and
-- neither can an environment until its data points are deleted in an earlier statement.

CREATE TABLE audit_log (
  id uuid PRIMARY KEY, organization_id uuid NOT NULL,
  at timestamptz NOT NULL DEFAULT now(), actor_type text NOT NULL, actor_id uuid,
  action text NOT NULL, resource_type text, resource_id uuid,
  outcome text NOT NULL, request_id text, detail jsonb
);
-- append-only: the app role gets INSERT and SELECT only
```

The application connects as a role that is not the table owner and cannot bypass RLS. Migrations run as a separate role.

## Data kinds

| Kind | Where | Notes |
|---|---|---|
| Raw payload | object storage or `telemetry.raw` | kept per retention policy; referenced by event |
| Protocol-native | event `native` field | register addresses, function codes, topic, headers |
| Decoded | event `decoded` | typed values with units |
| Canonical | `events`, `telemetry` | normalized, schema-versioned |
| Business | workflow outputs, connection results | per execution step |
| Execution record | `executions`, `execution_steps` | input and output stored by reference with redaction |
| Audit | `audit_log` | append-only |

### Event envelope (v1 draft)

```json
{ "id": "evt_...", "schema": "axtrelia.telemetry/1", "organization_id": "...",
  "source": { "connection_id": "...", "device_id": "...", "data_point_id": "..." },
  "occurred_at": "...", "received_at": "...",
  "decoded": { "value": 24.5, "unit": "degC", "quality": "good" },
  "native": { "protocol": "modbus-tcp", "unit_id": 1, "function": 3, "address": 100 },
  "raw_ref": "obj://...", "idempotency_key": "...", "trace_id": "..." }
```

## Indexes (initial)

Composite `(organization_id, <lookup column>)` on every tenant table; `(organization_id, project_id, name)` unique; telemetry `(organization_id, data_point_id, occurred_at DESC)` with range partitions by day or week; executions `(organization_id, workflow_id, started_at DESC)`; audit `(organization_id, at DESC)`. Add others only from query evidence.

## Retention `[assume]`

Defaults to confirm with owner and customers: raw payloads short, canonical telemetry medium, executions and deliveries medium, audit long. Retention is per organization, enforced by partition drop or scheduled delete. No numbers fixed here.

## Migrations and backup

SQLx migrations, forward-only, one per change, reviewed with the permission and RLS checklist. A CI test applies all migrations to an empty database and asserts every table with `organization_id` has RLS forced. Backups: managed PostgreSQL point-in-time recovery; restore drill before first customer. `[poc]`

## Implemented so far (migrations 0001 to 0008)

Tables: `organizations`, `audit_log`, `users`, `memberships`, `role_bindings`, `workspaces`, `projects`, `environments`, `connections`, `connection_secrets`, `assets`, `data_points`, `workflows`, `workflow_versions`, `deployments`, `executions`, `execution_steps`, `deliveries`, `runtimes`, `runtime_readings`. All have forced row-level security (a test fails the build otherwise).

Three transaction-local settings, all set by the server and never copied from a request:

| Setting | Meaning |
|---|---|
| `app.subject` | verified OIDC subject of the caller |
| `app.user_id` | the user row resolved from that subject |
| `app.organization_id` | the organization the caller works in, set only after an active membership in it was proven |

An unset or empty setting yields NULL and no row matches. The policies:

- Tenant tables (`organizations`, `audit_log`, `role_bindings`, `workspaces`, `projects`, `environments`): the row's organization equals `app.organization_id`.
- `users`: a caller sees its own row and the users that are members of the current organization; it can only create a row for its own subject.
- `memberships`: a caller sees its own memberships in every organization (this is how it proves access before choosing an organization) and all memberships of the current organization; writes only inside the current organization.
- `users` and `memberships` must not reference each other in their policies (PostgreSQL rejects recursive policies), which is why `memberships` keys on `app.user_id`.

Deviations from the sketch above:

- Default roles live in code (`authz::roles`); `role_bindings.role_name` stores the name. A `roles` table for custom roles arrives with custom roles.
- References between hierarchy levels use composite foreign keys that include `organization_id`, so a project cannot point at another organization's workspace, and a role binding cannot target another organization's membership.
- `audit_log` is append-only for the application role (no UPDATE or DELETE grant).
- A connection belongs to an environment, not to a project: production credentials are then separate records, and a grant limited to non-production cannot reach them. The connector catalogue is code, so there is no `connector_installs` table yet.
- Changing a connection's settings requires its credentials to be sent again, so stored ones cannot be pointed at another server.
- A runtime (`runtimes`) belongs to an environment and is `pending` (token made, not used), `active` (enrolled, with its 32-byte public key) or `revoked`. Only the SHA-256 of the enrolment token is kept, and the row is cleared when the token is used. `last_seen_at`, `bundle_sequence`, `buffered` and `dropped` are what the runtime last said about itself. Names are unique per environment.
- `runtime_readings` keeps one row per `(organization, runtime, key)`: the key is made on the device, so a batch sent twice stores nothing twice. Nothing trims it yet (see 10).
