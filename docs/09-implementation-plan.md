# 09 - Implementation plan

Rule: no module is built before the first vertical slice needs it. A feature is not complete because its UI exists; it needs API, authorization, audit, tests and docs.

## Environment facts (checked 2026-12-12)

Rust 1.99.1, Node 24.15.0, pnpm 12.4.1, Docker 29.7.2 are installed. `psql` is missing; use the PostgreSQL container's client. FigCraft 0.20.0 CLI is installed with `mcp` and `run` commands. `axtrelia/` is empty and not a git repository; initialise git only after the owner agrees.

## Milestones

| M | Goal | Done when (evidence) |
|---|---|---|
| M0 | Repo skeleton, CI, lint, formatting, dev compose with PostgreSQL | CI green on an empty workspace; migrations apply; RLS-lint test passes. **Done in v0.1.0** (29 tests) |
| M1 | Tenancy and authz core: organization, workspace, project, environment, memberships, roles, audit; IdP spike decided | The negative tests that apply to these features pass (N-01, N-02, N-06, N-07, N-09; see 04 for where the rest land); every endpoint declares a permission. **Done 2026-12-12:** authz core, schema, persistence, token verification, organization, hierarchy, member and role endpoints, the permission declarations and the IdP comparison |
| M2 | Plugin SDKs and registry; REST connector as the first plugin | conformance suite runs; adding a stub plugin touches only its crate and the registry line. **Done 2026-12-12:** connector SDK, conformance suite, outbound guard, REST connector, registry and catalogue endpoint. The provider SDK moves to M6, where the first provider needs it |
| M3 | Secrets and connections: schema-driven form, test with classified errors | secret never returned (test); form renders from manifest only. **Done 2026-12-12:** encrypted credentials, connection endpoints, tests of saved and unsaved settings, and the web app with sign-in, onboarding and a form drawn from the manifest, tested in a browser against the running system |
| M4 | Modbus TCP read connector and device registry, simulator-based tests | register read against simulator; byte/word order cases tested. **Connector done 2026-12-12:** the four read functions, the four byte and word layouts, faults of the device, the guard, through the API and the browser. **Registry done 2026-12-12:** assets and data points, their endpoints, a reading on demand, and the Devices screen, through the API and the browser |
| M5 | Canonical event, mapping, minimal workflow engine, execution history | kill-mid-run test recovers; duplicate delivery produces one side effect. **Engine done 2026-12-12:** the `workflows` crate with definition checks, canonical event, mapping, durable runs, recovery and idempotency, tested against PostgreSQL ([spike](research/2026-12-12-workflow-durability.md)). **API and screens done 2026-12-12:** workflows and runs endpoints with a runner that reads data points and calls connections by name, a recovery loop, and the Workflows and Runs screens, tested through the API (Modbus simulator to a REST stand-in) and in the browser |
| M6 | Notification subsystem with Telegram and Discord providers, delivery states, routing | provider conformance; failure and retry paths tested. **Done 2026-12-12 except routing:** Telegram and Discord as messaging connectors (the conformance suite now runs write operations), a `notify` node, the record of deliveries, a test message with a rate limit, the Notifications screen; tested against stand-ins through the API and in the browser. Routing by project and organization policy, and templates beyond `{{/pointer}}`, are not built; a generic webhook provider is deferred |
| M7 | **Slice complete:** Modbus → threshold → CRM REST (mock) → Telegram, via UI, with audit | demo script plus automated end-to-end test, tenant B cannot see tenant A's run. **Done 2026-12-12:** [the demonstration](12-demo.md) with a runnable device (`modbus-sim --example device`); `api_slice.rs` runs the whole path through the API and checks that another organization sees none of it; the browser journey runs it through the UI against a Telegram stand-in (`TELEGRAM_API_ADDR`); contracts [reviewed](05-plugin-contracts.md#review-after-the-first-slice). The Dashboard and Alerts screens are not built; the slice is run from Workflows, Runs and Notifications |
| M8 | Workflow designer UI, versions, staging and production with approval | approval and rollback tests. **Versions and deployments done 2026-12-12:** immutable versions, deployments with a second-person approval in production, rollback, runs using the live version (`api_deployments.rs`, `release.rs`, the generated negative tests), and the Deployments screen, in the browser as well. Recovery now picks up cut-off runs in parallel. **Designer done 2026-12-13:** the drawn canvas with a node panel and a JSON tab, covered by unit tests of the layout and edits, screen tests and the browser journey. Nodes are not dragged; connections are chosen from menus |
| M9 | Edge runtime, signed bundles, offline buffer | outage and duplicate tests. **Done 2026-12-13:** the `edge-protocol`, `runtimes` and `edge-runtime` crates and the `axtrelia-edge` program: enrolment with a one-time token, bundles signed with Ed25519 that a runtime verifies, keeps the previous one of and refuses when stale or meant for another runtime, polling of data points through the connectors, a SQLite buffer with a size cap that drops the oldest and counts them, batches that can be sent twice (`runtime_readings` keeps one per key), a heartbeat, and the Runtimes screen. Tested against a stub control plane (outage, lost answers, half-sent batches, tampered files) and the real one (`control.rs`, `api_runtimes.rs`), and in the browser with the real program. **Not built, on purpose:** running workflows on the runtime, sending credentials to it, mTLS, certificate rotation, retention of readings; see [the note](research/2026-12-13-edge-signing.md) |
| M10 | SMTP, a generic webhook provider, PostgreSQL connector, GraphQL read API (Scenarios 2 and 3) | all three MVP scenarios pass |

M7 is the checkpoint: review contracts against what the slice taught before building M8 onward.

## Admission rule for new connectors and providers

A new one enters the plan only with: a named user need, a verified protocol or API reference, a simulator or sandbox for CI, an owner for maintenance, and a security note (egress, writes, credentials).

## Spikes before committing (each timeboxed, each leaves a short note under `docs/research/`)

1. FigCraft: can `mcp` or `run` build components, variables and a prototype scripted from the CLI? Output decides how much design work is automated.
2. Identity: compare OIDC providers. Done: Keycloak is the reference provider ([note](research/2026-12-12-idp-comparison.md)).
3. Workflow durability: prototype the PostgreSQL step-persistence design and a crash test.
4. Wasmtime component host with async Rust (only when third-party plugins become real).
5. Authorization engine: custom evaluator vs Cedar or similar.
6. Edge signing algorithm and key custody. Done: Ed25519, key file on the control plane ([note](research/2026-12-13-edge-signing.md)).

## Quality gates

Rust: rustfmt, `clippy -D warnings`, unit and integration tests against a real PostgreSQL container, `cargo-deny`, `cargo-audit`. Frontend: ESLint, Prettier, `tsc`, component tests, Playwright end-to-end for the slice, axe accessibility checks. Contract: generated OpenAPI diffed in CI to flag breaking changes. Performance acceptance numbers wait for a workload model; none are set here.

## Test strategy (required for every milestone)

| Level | What it proves | Rule |
|---|---|---|
| Unit | one function or type, no I/O | next to the code; fast; no database |
| Integration | a module against real PostgreSQL (testcontainers), real RLS, real migrations | no database mocks; the app connects as the restricted role, never the owner |
| End-to-end | a real server on a real socket, real HTTP client; later also the browser (Playwright) | at least one per user-visible capability and per scenario |
| Negative | what must fail: cross-tenant, missing permission, expired grant, unsafe input | every endpoint declares its permission and appears in the generated permission table |
| Conformance | each connector and provider passes the SDK suite | registry test iterates all registered plugins |

A milestone is done only when its tests exist at every level that applies, pass in CI, and its doc is updated.

## Design track (FigCraft, runs beside the milestones)

| D | Work | Needed before |
|---|---|---|
| D1 | Spike: script components, variables and a prototype through `figcraft-cli run` or `mcp`; record what works | any other design work |
| D2 | Brand: logo directions, selected mark, icon, favicon, colour and type tokens; name clearance first | public launch |
| D3 | Slice screens: sign-in, organization and project, connections wizard, workflow designer, notification setup, execution inspector, alerts | M7 (the slice is demonstrated through the UI) |
| D4 | Remaining screens and the clickable prototype | M10 and beyond |

Mockups are specified screen by screen (route, states, permissions, API calls) so React components can follow them.

Status: D1 done ([spike note](research/2026-12-12-figcraft-spike.md)). D2 has tokens and a provisional mark; name clearance is not run. D3 has the filled state of the landing page, sign-in and every menu screen ([11](11-ui-screens.md)); loading, empty and error states and narrow layouts are still to do.
## Documentation upkeep

Any change to a contract in 05, 06 or 07 updates the doc in the same pull request, and an ADR when the decision changes.
