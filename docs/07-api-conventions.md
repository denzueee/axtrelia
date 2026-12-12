# 07 - API conventions

Illustrative contracts. The OpenAPI file generated from the code becomes the source of truth once it exists.

## Basics

- Base path `/api/v1`. Breaking change means a new major version; additive changes stay in v1.
- JSON, `snake_case` fields, RFC 3339 timestamps in UTC, prefixed string IDs: a type prefix and 32 hex digits (`org_`, `usr_`, `mbr_`, `rb_`, `wsp_`, `prj_`, `env_`). An id of the wrong shape or type is `404`.
- Auth: OIDC access token for users (`Authorization: Bearer`), API key or client credentials for service accounts (not built yet). Tenant comes from the credential (see 04). A `401` carries `WWW-Authenticate: Bearer` and never says why the token was refused.
- Every response carries `request_id`, also sent as `X-Request-Id`.
- Mutations accept `Idempotency-Key`; the server stores the result for a retention window and replays it.

## Envelopes

```json
{ "data": { "id": "conn_01J...", "name": "Jakarta Building Modbus", "status": "healthy" },
  "meta": { "request_id": "req_01J..." } }
```

```json
{ "error": { "code": "CONNECTION_AUTH_FAILED", "message": "The connection authentication failed.",
             "details": [{ "field": "auth.password", "issue": "rejected_by_server" }],
             "request_id": "req_01J..." } }
```

Lists: `GET .../environments/{env}/connections?limit=50&cursor=...&sort=-created_at&filter[status]=healthy` returns `data: []`, `meta.next_cursor`. Cursor pagination only.

## Status and error codes

| HTTP | Use |
|---|---|
| 400 / 422 | malformed / schema or business validation failure (`VALIDATION_FAILED`, with `details`) |
| 401 | missing or invalid credential (`UNAUTHENTICATED`) |
| 403 | authenticated, permission missing (`PERMISSION_DENIED`) |
| 404 | not found or not in your tenant (`NOT_FOUND`) |
| 409 | version or state conflict (`CONFLICT`) |
| 413 / 415 | body too large (`PAYLOAD_TOO_LARGE`) / not `application/json` (`UNSUPPORTED_MEDIA_TYPE`) |
| 429 | rate limit, with `Retry-After` |
| 502 / 504 | upstream target failure / timeout, with the connector error class |

Codes are stable strings, upper snake case, listed in the OpenAPI document. Error messages are safe to show and never include secrets or internal paths.

## Endpoint groups (MVP)

| Group | Examples | Permission |
|---|---|---|
| Auth and profile | `GET /me` (includes memberships) | authenticated |
| Org structure (built) | `POST /organizations` | authenticated |
| Org structure (built) | `GET /organizations/{org}`, `GET .../workspaces`, `GET .../workspaces/{ws}/projects`, `GET /organizations/{org}/projects/{project}/environments` | member; lists hold only what the caller can see |
| Org structure (built) | `POST .../workspaces`, `POST .../workspaces/{ws}/projects`, `POST .../projects/{project}/environments` | `workspace.create`, `project.create`, `project.manage` |
| Members and roles (built) | `GET`, `POST /organizations/{org}/members`, `POST .../members/{member}/status`, `POST .../members/{member}/role-bindings`, `DELETE .../role-bindings/{binding}` | `organization.manage`, within the limits in 04. A grant always names `scope_type` (and `scope_id` below the organization) and refuses unknown fields |
| Invitations | `POST /organizations/{org}/invitations` | `organization.manage` |
| Catalogue (built) | `GET /organizations/{org}/connectors`: each manifest with its schemas | member |
| Catalogue | `POST /connector-installs` | `organization.manage` |
| Connections (built) | under `/organizations/{org}/projects/{project}/environments/{env}`: `GET`, `POST .../connections`, `GET`, `PATCH`, `DELETE .../connections/{connection}`, `POST .../connections/{connection}/test`, `POST .../connections/test` (settings in the body, nothing stored) | `connection.view`, `.create`, `.update`, `.delete`, `.test`; storing credentials also needs `secret.manage` |
| Devices (built) | under `/organizations/{org}/projects/{project}/environments/{env}`: `GET`, `POST .../assets`; `PATCH`, `DELETE .../assets/{asset}`; `GET`, `POST .../data-points`; `PATCH`, `DELETE .../data-points/{point}`; `POST .../data-points/{point}/read` (one reading, audited, output over 64 KiB summarised). No route returns a single asset or data point: the lists do | `device.view`; `device.manage`; `device.command.read` for a reading |
| Devices (planned) | `POST /connections/{id}/discover` | `device.manage` |
| Workflows (built) | under `/organizations/{org}/projects/{project}`: `GET`, `POST .../workflows`; `GET`, `PATCH`, `DELETE .../workflows/{workflow}`. A definition is saved only if it can run: every reason it cannot comes back as a `422` detail whose `field` is the place in it (`definition/nodes/check/then`). Deleting a workflow deletes its runs; the audit log keeps what happened | `workflow.view`; `integration.design` to change |
| Runs (built) | under `.../environments/{env}`: `POST .../workflows/{workflow}/run` with `{ "input": {...}, "idempotency_key": "..." }`: `202` with the run, which then executes in the background; the same key again is `200` with `created: false` and starts nothing. `GET .../executions` (newest first, `?workflow=`, `?limit=`), `GET .../executions/{execution}` with its steps; each run carries the `version` it used, or null for the draft. A run that a restart cut off is picked up again | `workflow.execute` to start (not in production for an integration developer); `workflow.view` to read |
| Versions (built) | under `/organizations/{org}/projects/{project}/workflows/{workflow}`: `GET`, `POST .../versions` (optional `note`, at most 200 characters). A version is a copy of the draft and never changes; numbers count up from 1 | `workflow.view`; `integration.design` to keep one |
| Deployments (built) | under `.../environments/{env}`: `GET .../deployments` (newest first, `?workflow=`, `?limit=`; the live and waiting ones are always included), `POST .../deployments` with `{ "workflow", "version", "note" }`: `201` and live at once outside production; `202` in production, where it waits (`pending_approval`) and only one waits per workflow. `POST .../deployments/{id}/approve`, `.../reject` (optional `note`), `.../rollback`. A rollback puts the version before the live one back as a new deployment. Deciding what was decided already, or a second request while one waits, is `409`. Approving your own request is `403` `SELF_APPROVAL_NOT_ALLOWED`. A run in production without a live deployment is `409`; outside production it runs the draft | `deployment.create` (production also `deployment.promote`); `workflow.approve` to approve or reject; `deployment.rollback`; `workflow.view` to read |
| Runtimes (built) | under `.../environments/{env}`: `GET .../runtimes`; `POST .../runtimes` with `{ "name", "poll_seconds" }` (5 to 3600, default 30): `201` with the runtime and `enrolment_token`, shown this once and valid 24 hours; `POST .../runtimes/{runtime}/revoke`; `GET .../runtimes/{runtime}/readings` (newest first, `?limit=` 1 to 200). A name is unique in an environment (`409`). Audited as `runtime.create`, `runtime.enrol`, `runtime.revoke` | `runtime.view`; `runtime.manage` (an integration developer outside production only) |
| Runtime API (built) | not under `/api/v1` and not signed in with OIDC: `/runtime/v1/*`, called by the runtime. `POST /runtime/v1/enrol` with `{ "token", "public_key" }` answers the control plane's public key and works once (`403` for any token that is wrong, used, expired or of a revoked runtime; `422` for a key that is not one; `503` when the control plane has no signing key). `GET /runtime/v1/bundle` answers the signed bundle. `POST /runtime/v1/readings` takes 1 to 500 readings, each with its own `key`, and answers `{ stored, duplicates }`. `POST /runtime/v1/heartbeat` takes `{ bundle_sequence, buffered, dropped }`. Every call but the first carries `Authorization: AxtreliaRuntime org=…,id=…,ts=…,sig=…`, a signature over method, path, timestamp, organization, runtime and the SHA-256 of the body, within five minutes of the server's clock. Every way of failing that is the same `401`, so a caller learns nothing about which runtimes exist. The edge needs to reach `/runtime/` at the same address as the app; a reverse proxy forwards `/api/` and `/runtime/` | the runtime's own key |
| Workflows (planned) | `POST /workflows/{id}/test` | `integration.test` |
| Deployments | `POST /deployments`, `POST /deployments/{id}/approve`, `POST /deployments/{id}/rollback` | `deployment.create`, `workflow.approve`, `deployment.rollback` |
| Notifications (built) | under `.../environments/{env}`: `GET .../deliveries` (newest first, `?limit=`): every message sent, by a run or a test, with its state, attempt, error and the run and node it came from. `POST .../notifications/test` with `{ "channel": "<connection id>", "text": "..." }` (text optional, 1 to 500 characters) sends one message through a channel. A channel is a connection of a messaging connector, made with the connections endpoints. A provider that refuses is `200` with the delivery in state `failed` and the reason; `422` if the connection is not a channel; `404` if it is not in this environment; `429` (`RATE_LIMITED`) if the same channel was tried in the last 10 seconds. Audited as `notification.test` | `notification.view`; `notification.test` |
| Notifications (planned) | `POST /channels/{id}/test` for unsaved settings, routing rules | `notification.manage` |
| Alerts | `GET /alerts`, `POST /alerts/{id}/acknowledge`, `/resolve` | operator scope |
| Audit (built) | `GET /organizations/{org}/audit-events`: newest first, `?limit=` (1 to 200, default 50), `?action=` (the action starts with it, at most 100 characters; a literal prefix, not a pattern), `?outcome=allowed|denied|failed`, `?before=` (the `next` of the page before). Answers `{ events, next }`, where `next` is null on the last page. Each event has who (`actor_type`, `actor_id`, `actor_name` when the user is visible to the caller), the action, the resource, the outcome, the request id and the detail. Reading it is not itself audited. A cursor from another organization finds nothing | `audit.view` |
| Roles (built) | `GET /organizations/{org}/roles`: the default roles, each with its permissions and whether one is held outside production only, so a person choosing a role sees what it gives | `organization.manage` |

Every endpoint below an organization carries the organization in its path, so the tenant is always named by the request and then proven by a membership.

Each endpoint declares its access (signed in, member, or a permission) where its route is added, and the same declaration is what enforces it, so a route without one does not compile (`control_api::access`). The negative tests are generated from those declarations. Request and response types and the error set are not declared yet; they arrive with the OpenAPI document.

A node is visible to a member who holds `organization.view` on it or on anything below it. A member asking for a node it cannot see, the organization included, gets `404`, for reads and for refused writes below the organization alike. Both are audited. Cursor pagination is not built yet: the hierarchy lists return everything.

## Sample: test a connection

`POST /api/v1/organizations/{org}/projects/{project}/environments/{env}/connections/conn_01J.../test` → `200`

```json
{ "data": { "ok": false, "error_class": "timeout", "retryable": true,
            "checked_at": "2026-12-12T08:00:00Z", "latency_ms": null },
  "meta": { "request_id": "req_01J..." } }
```

A failing test is a successful call with `ok: false`; the HTTP error is reserved for problems with the request itself.

### Connection bodies

Create takes `name`, `connector_id`, `config` (checked against the connector's `config_schema`), `credentials` (name to value, checked against `auth_schema`) and `writes` (default `false`). `PATCH` takes any of `name`, `config`, `writes` and `credentials`; an absent field keeps what is stored, and `credentials` replaces the whole set. Changing `config` of a connection that has credentials requires `credentials` in the same request, so a stored secret is never sent to an address it was not entered for. For the same reason a draft test uses only the credentials in its body.

Answers never hold a credential value. Its name, version and time of change are listed for holders of `secret.view_metadata`; for everyone else the field is absent. A test is recorded in the audit log, a draft test with the settings tried.

## Sample: sensitive operation

`POST /deployments` to a production environment returns `202` with `status: "pending_approval"`. The approver calls `POST /deployments/{id}/approve`; the requester receives `403 SELF_APPROVAL_NOT_ALLOWED`.

## Frontend mapping and mock states

Every UI feature maps to one row above. The mock layer (MSW) serves success, validation failure (422), permission denied (403), cross-tenant (404), network failure, empty and slow-loading states from the same OpenAPI examples, so prototype screens and tests use identical contracts.

## GraphQL read API (published)

Single schema composed from the canonical model for one organization. This is composition inside AXTRELIA, not GraphQL Federation: there are no independent subgraph services. Depth, complexity and rate limits are mandatory, introspection is off for anonymous clients, and each field resolver checks the same permissions as the REST layer.
