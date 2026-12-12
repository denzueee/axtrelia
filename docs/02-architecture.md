# 02 - System architecture

## Shape

```
                      +-------------------- Control plane (modular monolith, Rust) --------------------+
 Browser (React) ---> | api (Axum) -> modules: identity-link, tenancy, authz, catalog, connections,    |
                      | assets, workflows, notifications, deployments, audit, observability-api       |
                      | PostgreSQL (RLS)   outbox   KMS (envelope keys)   object storage (artifacts)  |
                      +-------------------------------+-----------------------------------------------+
                                                      | signed deployment bundles, config, commands
                                         outbound-only mTLS stream (runtime dials the control plane)
                                                      v
                      +-------------------- Data plane: runtime (separate binary) --------------------+
                      | scheduler -> workflow executor -> connector host -> protocol adapters           |
                      | local store (SQLite) for buffer and state    local policy enforcement           |
                      +-------------------------------+-----------------------------------------------+
                                                      v
                                 Modbus / MQTT / REST / DB targets (private networks stay private)
```

## Control plane and data plane

`[rec]` Separate **binaries** from day one, keep **one deployment** for cloud MVP.

| | Control plane | Data plane (runtime) |
|---|---|---|
| Owns | tenants, users, config, versions, approvals, audit | execution, polling, buffering, retries |
| State | PostgreSQL | PostgreSQL (cloud runtime) or SQLite (edge) |
| Talks to devices | never | yes |
| Failure effect | cannot edit or deploy; runtimes keep running the last approved bundle | cannot run workflows; control plane stays usable |

The runtime in cloud mode is the same binary as on the edge, started with a different storage backend. This avoids two execution paths.

## Modules (control plane)

One Rust workspace, one crate per module. Dependency rule: modules depend on `shared` and on other modules only through public trait crates (`*-api`), never on each other's internals. `[rec]` Enforce with `cargo-deny` bans plus a CI check on the dependency graph.

```
axtrelia/
  backend/
    crates/
      shared-kernel/        ids, tenant context, errors, time, pagination
      shared-infra/         db pool, migrations, tenant transactions (later: tracing, retry, timeout)
      net-guard/            outbound address policy and the SSRF-guarded http client; no database, so runtimes can use it
      test-support/         dev-only: real PostgreSQL in Docker, owner migrations, restricted app role
      tenancy/  identity-link/  authz/  catalog/  connections/  assets/
      workflows/  notifications/  alerts/  deployments/  audit/  secrets/
      canonical-data/       event envelope, schema registry
      control-api/          Axum routers only; no business logic
      runtime-core/         executor, scheduler, store trait
      runtime-bin/          edge and cloud runtime binary
      connector-sdk/        traits, manifest, test kit
      provider-sdk/         notification traits, manifest, test kit
      connectors/modbus-tcp/  connectors/rest/  connectors/postgres/  connectors/graphql/
      providers/telegram/  providers/discord/  providers/smtp/  providers/webhook/
    migrations/
  frontend/                 React app, one package (see 11)
    src/lib/                API client, sign-in, schema forms; no React components
    src/components/         shared pieces
    src/pages/              one file per screen
    e2e/                    browser tests of the whole system
  design/                   tokens and mockup
  contracts/                openapi.json, JSON Schemas, WIT files (if WASM)
  infra/                    compose files, deploy manifests
  docs/
```

The web app is one package until a second consumer exists. Tokens are defined once, in `design/tokens.json`, and consumed by both the app (at build time) and the mockup. `[rec]` Add an accessible headless component library when a control needs more than the native element gives.

## Connector and provider registration

Compile-time registry in the composition root (`control-api/src/registry.rs`; the runtime gets its own). Adding a connector means: a new crate implementing the SDK trait, its manifest and conformance test, one line in the registry and the dependency entries in `Cargo.toml`. No other code changes; a test refuses a registered connector that does not run the suite. See 05 and ADR-005.

## Deployment models

| Model | Shape | Notes |
|---|---|---|
| Cloud SaaS | control plane replicas + runtime pool + managed PostgreSQL | single region in MVP `[rec]` |
| Self-hosted | Docker Compose: control plane, runtime, PostgreSQL | no Kubernetes needed |
| Hybrid | cloud control plane + edge runtimes per site | edge dials out only |

Scaling triggers `[assume]`, to be replaced with measurements: add control-plane replicas when API p95 latency or CPU stays high for the monitoring window; split runtime pools when one tenant's load affects others; move telemetry to a dedicated store when partition maintenance or query time on telemetry becomes the top cost. No numeric thresholds until a load model exists.

## Edge runtime

| Topic | Design `[rec]` |
|---|---|
| Identity | per-runtime key pair created on the device; control plane issues a short-lived certificate after a one-time enrolment token |
| Transport | outbound mTLS stream (gRPC or WebSocket); no inbound port |
| Config | signed bundles (workflow versions, connection definitions, policy). Runtime verifies signature and version before activation; keeps previous bundle for rollback |
| Secrets | delivered encrypted to the runtime key; held in memory or in an OS keystore; never written in plaintext |
| Offline | continues running the active bundle; events buffered in SQLite with a size cap and drop policy; commands from the cloud refused while offline |
| Sync | events carry idempotency keys; cloud ignores duplicates |
| Certificates | rotation before expiry; expiry raises an alert |
| Resource limits | per-connector concurrency and memory caps |

### Built in M9 (v1)

Decisions and their limits are in the [note](research/2026-12-13-edge-signing.md). Compared with the table above:

| Topic | Built |
|---|---|
| Identity | per-runtime Ed25519 key pair made on the device; a one-time token, valid 24 hours, trades for the control plane's public key, which the runtime pins. Only the public half is stored |
| Transport | outbound HTTPS requests, each signed with the runtime's key (method, path, timestamp, body hash); no inbound port. Not mTLS yet |
| Config | a bundle (workflows, connections without credentials, data points) signed by the control plane. The runtime checks signature, target and sequence before it activates one, keeps the previous, and re-checks the one that runs against the pinned key each round, so a changed database file is not run |
| Secrets | not delivered. A connection with credentials is reported as unusable on the runtime |
| Offline | keeps reading with the bundle that runs; readings wait in SQLite up to a cap, then the oldest are dropped and counted, and the count reaches the control plane. There are no remote commands yet, so none to refuse |
| Sync | each reading has a key made on the device; a batch is removed from the buffer only after the answer, and a second send of it stores nothing twice |
| Certificates | none |
| Resource limits | one connection per round and a 15 second deadline; no per-connector caps yet |

`runtime-core` and `runtime-bin` in the layout above did not appear as such: the program is `edge-runtime` (library and `axtrelia-edge`), the wire types are `edge-protocol`, and the control plane's persistence is `runtimes`.

## Data

Separate stores by access pattern: operational state in PostgreSQL; high-volume telemetry in time-partitioned PostgreSQL tables for the MVP `[rec]`; raw payloads and large artifacts in object storage. A dedicated time-series store is a later decision triggered by measurement, not by preference. Details in 06.

## Observability

OpenTelemetry for traces, metrics and logs `[rec]`. Every request and execution carries `request_id`, `trace_id`, `tenant_id`, `execution_id`. Secrets and message bodies are redacted by a shared logging layer.

## Cost model

Not produced. It needs a workload model (devices, polls per second, executions per day, retention). Cost drivers to model once those exist: managed PostgreSQL size and storage, telemetry retention, runtime compute, observability ingestion, egress, edge hardware. Listed in 10 as a later deliverable.
