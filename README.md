# AXTRELIA

Universal system integration and orchestration platform: connect industrial devices, enterprise applications, APIs and databases, then orchestrate them with visual, auditable workflows.

> **Status: early design and foundation work.** Nothing here is production-ready, and the name and all contracts are provisional.

## What it aims to do

- Connect OT systems (starting with Modbus TCP, read-only) and enterprise systems (REST, PostgreSQL, GraphQL) through independent connector plugins.
- Normalize data into a canonical event model while keeping the original protocol data.
- Run workflows with retries, idempotency and an execution history, in the cloud or on an edge runtime.
- Send alerts through tenant-configured notification providers.
- Keep tenants isolated, every sensitive action authorized server-side and audited.

## Repository layout

| Path | Content |
|---|---|
| `docs/` | Design documents: requirements, architecture, decisions, contracts. Start at [docs/README.md](docs/README.md) |
| `backend/` | Rust workspace: `shared-kernel`, `authz`, `shared-infra` (database helpers), `audit`, `tenancy` (users, memberships, organizations, hierarchy), `control-api`, `test-support` (PostgreSQL test harness), SQL migrations |
| `compose.yaml`, `infra/` | Local PostgreSQL and its role setup for development |

## Development

Requirements: Rust (version pinned in `rust-toolchain.toml`) and Docker.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features   # integration tests start PostgreSQL in Docker
```

Run the service locally:

```sh
docker compose up -d postgres
export MIGRATION_DATABASE_URL=postgres://postgres:postgres@127.0.0.1:20052/axtrelia   # owner role, migrations only
export DATABASE_URL=postgres://axtrelia_user:axtrelia_dev@127.0.0.1:20052/axtrelia    # restricted role the service uses
cargo run -p control-api -- migrate
cargo run -p control-api
```

The service refuses to start if `DATABASE_URL` points at a superuser or a role that bypasses row-level security, because that would silently disable tenant isolation. Health endpoints: `/healthz` (liveness) and `/readyz` (database reachable, bounded by a 2 second timeout).
See [CONTRIBUTING.md](CONTRIBUTING.md) for branching, commit and review rules.

## License

Not decided yet. Until a license file is added, all rights are reserved.