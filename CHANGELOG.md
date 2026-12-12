# Changelog

All notable changes are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow [Semantic Versioning](https://semver.org/). While the major version is 0, anything may change.

## [Unreleased]

### Added
- Workflow designer: the workflow drawn as nodes in rows from the start, a panel to change the picked node (fields, where it goes next, rename, start, delete), buttons to add each kind of node, and nodes the server refused marked on the canvas. The JSON of the definition is a second tab. Leaving the browser tab with unsaved changes asks first.
- Versions of a workflow: keeping the draft as a version, which never changes afterwards.
- Deployments (migration `0007`): a version is put to work in an environment, at once outside production and, in production, after a second person approves it. The person who asked cannot approve (`SELF_APPROVAL_NOT_ALLOWED`). A rollback puts the version before back as a new entry; the history is only appended to while the workflow exists, and the audit log keeps it after.
- A run uses the live version of its workflow and records it. In production a workflow with no live deployment does not run (`409`); elsewhere it runs the draft.
- Deployments screen: versions, the request that waits with Approve and Reject, the history, and rollback. Runs show the version they used.

- Edge runtimes (migration `0008`; crates `edge-protocol`, `runtimes`, `edge-runtime`): a runtime is made in an environment and enrols with a one-time token (24 hours, kept only as a hash). It makes its own Ed25519 key on the device and the control plane keeps only the public half.
- The `axtrelia-edge` program (`enrol`, `run`, `status`): fetches the signed bundle and runs it only if the signature, the target and the sequence check out, keeps the previous one, and re-checks the running one against the pinned key every round. It reads the data points through the connectors, keeps readings in SQLite (a cap drops the oldest and counts them), sends them in batches that can be repeated without storing anything twice, and says it is alive. It only calls out. Readings are named by asset and data point, a batch the control plane calls invalid is let go and counted instead of blocking the rest, `enrol` refuses a control address that is not `https://` (except this machine; `--allow-http` for a trusted network), and a bundle number never falls below what the runtime runs even if the control plane's clock was put back.
- API: `GET`, `POST .../runtimes`, `.../revoke`, `.../readings` (`runtime.view`, `runtime.manage`) and the signed runtime API `/runtime/v1/{enrol,bundle,readings,heartbeat}`, where every failure to authenticate is the same `401`. `SIGNING_KEY_FILE` and `control-api signing-key` for the control plane's key.
- Runtimes screen: add a runtime and see the enrolment command once, whether each one is online, what waits to be sent and what was dropped, its recent readings, and revoke.
- [Research note](docs/research/2026-12-13-edge-signing.md) on the signature algorithm and where the keys live.
- API: `GET .../audit-events` (paged by a cursor, filtered by action prefix and outcome, `audit.view`) and `GET .../roles` (the default roles and what each holds, `organization.manage`).
- Members, Audit log and Settings screens: who has which role and where, giving and removing a role, suspending; the trail with filters and older entries; the layout of the organization with forms to add workspaces, projects and environments, and the user id to give to an administrator. The frame's project and environment switchers update when something is added.
- The audit trail shows ids as the rest of the API does (`rtm_…` for a runtime, `wsp_…` for a workspace and so on).
- Dashboard screen, where a returning person lands (a first sign-in still starts at Connections): what needs a person (failed runs, offline runtimes, dropped readings, messages not sent, versions waiting for approval), six counts that link to their screens, and the latest runs.
- Not in this release, on purpose: running workflows on a runtime, sending credentials to one, mTLS, certificate rotation, retention of readings.

### Changed
- `/runtime` is forwarded to the control API by the development server, next to `/api`.
- Runs that a restart cut off are picked up together (up to eight at a time) instead of one after the other.

## [0.8.0] - 2026-12-12

Milestone M7: the first slice, complete.

### Added
- `api_slice.rs`: a Modbus read, a threshold, a ticket in a business system and a message in a chat, through the API, with every call audited and another organization seeing none of it.
- The browser journey now runs the slice: a workflow with a `notify` node, a Telegram channel tried against a stand-in, and the record of messages linking to the run.
- `TELEGRAM_API_ADDR`: points Telegram at a Bot API server on a private address. It needs `ALLOW_PRIVATE_EGRESS` and can never name a public host.
- `cargo run -p modbus-sim --example device [celsius]`: a device to point the demonstration at.
- [docs/12-demo.md](docs/12-demo.md), and a review of the contracts after the slice.

## [0.7.0] - 2026-12-12

Milestone M6: notifications.

### Added
- Telegram and Discord providers (`connectors/telegram`, `connectors/discord`): plain text, a bot or a channel webhook, errors in the shared classes with fixed texts. A message pings nobody on Discord. These are the two providers for now; a generic webhook is deferred.
- A `notify` node in workflows: sends a message through a channel, with `{{/pointer}}` values from the run filled in, once per run under a stable key.
- `notifications` crate and migration `0006`: the record of every message (accepted, sent or failed) with the run and node it came from.
- API: `GET .../deliveries` and `POST .../notifications/test`, which sends one message through a channel, at most one every 10 seconds per channel (`429`, `RATE_LIMITED`), and answers `200` with the reason when the provider refuses. `notification.view` for every role that can see a project.
- Notifications screen: channels with a test message, and the recent messages; a channel is added with the form of its provider.
- Research note on what the two providers promise.

### Changed
- The conformance suite also runs write operations, so a plugin cannot ship a write it never exercised.
- Channels are not listed among the connections, and need no "allow writes".

### Fixed
- Editing a connection whose provider always requires a credential (such as a bot token) said the credential was missing although it was stored.

## [0.6.0] - 2026-12-12

Milestone M5: workflows and runs.

### Added
- `workflows` crate: workflow definitions (read a data point, condition, map, call) checked before they are stored; the canonical telemetry event; and a durable engine that keeps every step in PostgreSQL, picks up a run whose worker died, retries with a stable idempotency key and makes a delivery that arrives twice one run.
- API: workflows and runs. A workflow is saved only if it can run, and every reason it cannot comes back against the place in the definition. A run is started with an optional idempotency key, executes in the background, calls a write operation once with a stable key, and is picked up again after a restart. Calls made by a run are audited.
- `workflow.view`, held by every role that can see a project.
- Web app: Workflows (each one's steps in order, the definition beside its flow, start a run) and Runs (the list, and one run with every step's input, output and error).
- Definitions name assets, data points and connections instead of pointing at ids, so one workflow runs in every environment of the project.
- Migration `0005`: `workflows`, `executions` and `execution_steps`, with row-level security and a read-only dispatcher scope for finding unfinished runs.

## [0.5.0] - 2026-12-12

Milestone M4: Modbus TCP and the device registry.

### Added
- Modbus TCP connector: reads coils, discrete inputs, holding and input registers, decodes 16 and 32-bit integers and floats in any byte and word order, and cannot write. Only private addresses are dialled.
- `modbus-sim`: a Modbus device in memory, with faults on demand, for tests and demonstrations.
- `net_guard::connect_tcp`: TCP connections through the same address guard as HTTP.
- The web app shows the Modbus form, drawn from its manifest like every other.
- Device registry: migration `0004` and the `devices` crate, with assets and the data points read from them, each through a connection and one read operation.
- Endpoints to list, create, change and delete assets and data points, and to read a data point now (audited as `data_point.read`).
- Devices screen in the web app: assets with their data points, read one or all, and forms drawn from the operation's input schema.
- `ui_schema.order.input` gives the field order of an operation's input; the manifest check requires every input property to be named once.

### Changed
- A connection that data points read through cannot be deleted: `409`.
- Migrations are embedded again when a migration file changes.

## [0.4.0] - 2026-12-12

Milestone M3: secrets, connections and the first web app.

### Added
- Web app: sign-in with PKCE, onboarding, and connections (list, test, create, edit, delete) with forms drawn from connector manifests, checked by browser tests against the running system.
- Public client `axtrelia-web` in the development identity provider.
- `ui_schema.show_when` in connector manifests says which fields a form shows for a choice; the REST connector uses it.
- Mockup of the whole web app: landing page, sign-in, onboarding and every menu screen, with a clickable prototype and a check of its layout and links in CI.
- Connection endpoints: list, create, read, change, delete, and tests of saved and unsaved settings. Credentials are never returned; storing them needs `secret.manage`.
- `control-api keygen <id>` prints a master key line for the key file.
- `ALLOW_PRIVATE_EGRESS`, off by default, lets connectors reach private networks.
- Migration `0003` and the `connections` crate: connections per environment with encrypted, versioned credentials. New settings require the credentials again.
- `secrets` crate: envelope encryption for stored credentials, bound to where each value belongs, with a key file that supports rotation.

### Changed
- New colour tokens, with a dark navigation bar and alternative accents to choose from.
- The service now requires `SECRET_KEY_FILE`.

## [0.3.0] - 2026-12-12

Milestone M2: the plugin contract and the first connector.

### Added
- Connector registry and `GET /api/v1/organizations/{org}/connectors`, the catalogue with each manifest.
- REST connector: `get` and `send`, four authentication types, confined to its base URL. Writes need a connection opened for them; writes to devices stay disabled.
- `net-guard` crate: the outbound address policy and an HTTP client that enforces it, for every address a user configures.
- `connector-sdk` crate: plugin manifest checks, connector traits, a host layer that refuses writes and enforces schemas and deadlines, and a conformance suite.

## [0.2.0] - 2026-12-12

Milestone M1: tenancy and access control.

### Added
- A development Keycloak (`docker compose --profile idp up -d`) and an end-to-end test proving that its access tokens sign in while ID, refresh and wrong-audience tokens are refused. Keycloak is the reference identity provider; no code is specific to it.
- Endpoints to list, add, suspend and reactivate members and to grant and revoke roles. Nobody can hand out or take away access they do not hold, or change their own.
- Endpoints to create and read organizations, workspaces, projects and environments. Each route declares the access it requires and is enforced from that declaration; refusals are audited.
- Workspace, project and environment creation is audited.
- Design of the first slice: tokens for light and dark themes, a provisional mark, generated screens with a screen-by-screen guide, and a contrast check in CI.
- `auth` crate: verifies OpenID Connect access tokens with asymmetric keys only, loaded from a JWKS document.
- `GET /api/v1/me`: the authenticated caller and its memberships. Unauthenticated requests get `401` with `WWW-Authenticate: Bearer`.
- The service now requires `AUTH_ISSUER`, `AUTH_AUDIENCE` and `AUTH_JWKS_FILE`.
- `authz` crate: permission catalogue, default roles and a pure, fail-closed decision function with scope, expiry, non-production restriction and approval rules.
- Migration `0002`: users, memberships, role bindings, workspaces, projects and environments with forced row-level security driven by three server-set settings, and composite foreign keys that make cross-organization references impossible.
- `tenancy` crate: users, memberships, organization creation (the creator becomes owner, audited), hierarchy, entitlement loading and resource paths. Adding a member, binding a role and changing a member's status are audited; a member cannot change its own membership; a role can only be bound to a scope inside the organization.
- `audit` crate: append-only audit records written in the same transaction as the change.

### Changed
- Ids in API responses are prefixed (`org_...`, `usr_...`), as the API conventions describe.
- Database helpers moved to the `shared-infra` crate and the PostgreSQL test harness to `test-support`, so other crates can reuse them. Service behavior is unchanged. The lockfile picks up `tokio` 1.54.2 and the unused test-container dependencies were removed from `control-api`.

## [0.1.0] - 2026-12-12

### Added
- Foundation design documents: requirements, architecture, ADR-001 to ADR-012, tenancy and RBAC, plugin contracts, data model, API conventions, security baseline, implementation plan.
- Rust workspace with `shared-kernel` (identifiers, tenant context, error taxonomy) and `control-api` (`/healthz`, `/readyz`, request ids, standard envelopes).
- First migration: `organizations` and `audit_log` with forced, fail-closed row-level security and an append-only audit log for the application role.
- Startup check that refuses a database role able to bypass row-level security.
- CI: format, clippy, tests (unit, integration on PostgreSQL in Docker, end-to-end) and a `cargo-deny` supply-chain check.
- Local development database and role setup (`compose.yaml`, `infra/`).

[Unreleased]: https://github.com/denzueee/axtrelia/compare/v0.6.0...HEAD
[0.6.0]: https://github.com/denzueee/axtrelia/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/denzueee/axtrelia/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/denzueee/axtrelia/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/denzueee/axtrelia/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/denzueee/axtrelia/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/denzueee/axtrelia/releases/tag/v0.1.0