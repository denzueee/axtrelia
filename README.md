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
| `backend/` | Rust workspace: `shared-kernel`, `control-api`, SQL migrations |
| `compose.yaml` | Local PostgreSQL for development |

## Development

Requirements: Rust (version pinned in `rust-toolchain.toml`) and Docker.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features   # integration tests start PostgreSQL in Docker
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the rules every change follows.

## License

Not decided yet. Until a license file is added, all rights are reserved.