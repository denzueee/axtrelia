# 03 - Architecture decision records

Format: context, decision, alternatives, consequences, status. Status: **accepted** by the owner on 2026-12-12. A later change replaces an ADR through a new ADR that links back to it.

## ADR-001 Modular monolith for the control plane
- Context: one small team, strong consistency needs across tenancy, authz and audit.
- Decision: one deployable, one crate per module, enforced boundaries. Runtime is a separate binary.
- Alternatives: microservices per domain (more ops, distributed transactions), single crate (boundaries erode).
- Consequences: simple deployment; a module can be extracted later because it already talks through traits.

## ADR-002 PostgreSQL as the primary store
- Decision: PostgreSQL for operational data, outbox queue and (MVP) partitioned telemetry. Row-level security as defense in depth.
- Alternatives: a separate broker and time-series DB from day one (more parts to run).
- Consequences: one backup story. Revisit telemetry and queueing when measurements say so (ADR-011).

## ADR-003 Rust stack candidates
- Decision `[rec]`: Tokio, Axum, Tower, SQLx (compile-checked SQL, no ORM), Serde, tracing and OpenTelemetry, utoipa for OpenAPI.
- Alternatives: SeaORM (more abstraction, less visible SQL).
- Consequences: versions are chosen at scaffold time after reading each crate's current docs. `tokio-modbus` was the Modbus candidate: MIT/Apache-2.0, TCP client and server `[verified]`; release cadence `[unverified]`.
- Modbus, decided in M4: the connector carries its own codec for the four read functions (`connectors/modbus-tcp/src/protocol.rs`, about 200 lines with the specification's examples as tests) instead of a dependency. A client library brings the write functions with it, and "the device is never written to" is then a check to keep; here it is the absence of any code that could write. The simulator (`modbus-sim`) writes the format out again on its own, so a mistake in the codec is not repeated by its stand-in. Revisit if RTU, TLS or writes are ever needed.

## ADR-004 Identity from an OIDC provider
- Decision: AXTRELIA stores user profile links and memberships, not passwords. Login, MFA, email verification and password reset belong to the IdP.
- Alternatives: own identity system (large security surface).
- Provider `[rec]`: any provider that issues JWT access tokens signed with RS256, ES256 or EdDSA for an audience dedicated to the API. Keycloak is the reference for development and CI: Apache-2.0 `[verified]` and tested end to end. ZITADEL and authentik were compared on licence and token format but not run ([spike](research/2026-12-12-idp-comparison.md)).
- Consequences: no provider-specific code. SAML arrives with the IdP, not with AXTRELIA code. An operator who sets the audience to a client id would let ID tokens through, so the README forbids it.

## ADR-005 Plugin isolation
- Options: compile-time, native dynamic libraries, WASM components, external processes.
- Decision `[rec]`:
  - **First-party connectors and providers: compile-time crates.** Safest and simplest.
  - **Third-party, compute or HTTP-only: WASM components in Wasmtime** (later). Wasmtime lists the component model as Tier 1 `[verified]`; the Rust async host cost is `[poc]`.
  - **Third-party needing raw sockets or OS access: separate process** with a gRPC contract and OS-level limits (later).
  - **Native dynamic libraries: rejected** (no isolation, ABI fragility).
- Consequences: "register without editing core" means one registration line in a composition root for compiled plugins. Accepted trade-off.

## ADR-006 Workflow engine
- Decision `[rec]`: small custom durable engine. Execution state is persisted per node step; side effects use idempotency keys; retries and timeouts live in one shared policy module.
- Alternatives: Temporal (powerful, heavy to run, offline edge not its target `[unverified]`), n8n or Node-RED embedding (licence and multi-tenancy limits `[unverified]`).
- Consequences: we own correctness. Mandatory chaos tests (kill mid-step, duplicate delivery). Node set stays small. No arbitrary code node in MVP.
- Built in M5 and tested as described: [spike note](research/2026-12-12-workflow-durability.md). Nodes: read a data point, condition, map, call. No loops yet.

## ADR-007 Organization equals tenant
- Decision: Account (billing owner) contains one or more Organizations. Organization is the tenant and the isolation boundary. Workspace, project and environment are inside it.
- Consequences: `organization_id` on every tenant table. Cross-organization sharing is not supported in MVP.

## ADR-008 Shared database with tenant_id and RLS
- Alternatives: schema per tenant, database per tenant.
- Decision: shared schema, `organization_id` column, RLS policies keyed on a session setting, plus application checks.
- Migration path: large or regulated tenants can move to a dedicated database because every row already carries `organization_id`.
- Consequences: every query runs inside a transaction that sets the tenant context; a lint or test fails any table lacking the column or policy.

## ADR-009 Authorization model
- Decision: RBAC with scope binding on the resource hierarchy, a small set of attribute conditions (environment, device class), explicit deny only for named guard rules (production device write). Behind an `Authorizer` trait so the engine can change.
- Alternatives: Cedar, OpenFGA, Casbin `[unverified]`: evaluate in a spike once the permission catalogue stabilizes.

## ADR-010 Secrets
- Decision: envelope encryption. One data key per stored value, wrapped by a master key; ciphertext and wrapped key in PostgreSQL with a version; plaintext only inside the runtime or the request that needs it. No custom cryptography; use audited libraries. The master key is read from a key file today; a cloud KMS replaces that step before hosting.
- Changed 2026-12-12: the first draft had one data key per organization. A key per value needs no key table and keeps each value's damage separate.
- Alternatives: HashiCorp Vault (strong, another system to run; reconsider for self-hosted enterprise).

## ADR-011 Queue and event transport
- Decision: MVP uses a PostgreSQL outbox with `FOR UPDATE SKIP LOCKED` workers. Introduce NATS JetStream or similar only if measurement shows PostgreSQL queueing is the bottleneck or edge fan-in needs it.
- Consequences: fewer moving parts now; migration is behind a `JobQueue` trait.

## ADR-012 API and frontend contracts
- Decision: OpenAPI generated from Rust handlers; TypeScript client generated from it; forms for connectors and providers rendered from their JSON Schemas. Frontend: Vite, React Router, TanStack Query, React Hook Form with Zod where hand-written, React Flow for the canvas `[rec]`. Zustand only if shared client state appears.
- Consequences: no manually duplicated DTOs. The schema-form package is the only place that interprets JSON Schema.
- Built so far (M3): Vite, React, React Router and `oidc-client-ts`. No OpenAPI document exists yet, so `frontend/src/lib` declares the response types by hand; generating them replaces that code. TanStack Query and React Hook Form are left out until a screen needs more than one small loader and one form built from a schema. `frontend/src/lib/schema.ts` is the only place that interprets JSON Schema.
