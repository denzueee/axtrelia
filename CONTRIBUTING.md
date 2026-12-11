# Contributing

Design and decisions live in `docs/` (start at `docs/README.md`). Contracts are version 0 until the first vertical slice proves them.

## Checks

- Rust, same as CI: `cargo fmt --all --check && cargo clippy --workspace --all-targets --all-features -- -D warnings && cargo test --workspace --all-features`
- Integration tests start PostgreSQL through testcontainers, so Docker must be running.
- Frontend: `pnpm lint && pnpm typecheck && pnpm test`, end-to-end with `pnpm e2e`.

## Tests

A change is not done without the levels that apply to it: unit tests, integration tests against a real PostgreSQL (no database mocks), and end-to-end tests through the HTTP API and the browser. Authorization and tenant isolation need negative tests (`docs/04-tenancy-rbac.md`, N-01 to N-10).

## Rules

- `organization_id` comes from the credential, never from the request. Every tenant table has it and a forced row-level-security policy.
- Connectors and notification providers are independent crates implementing the SDK traits and passing the conformance suite. Protocol logic stays inside its crate.
- No `unwrap`, `expect` or `panic` outside tests. No secret in logs, responses or the frontend.
- Device writes stay disabled until approval, allowlist and audit are built.
- Update the matching doc in `docs/` in the same change as a contract.
- This repository is public: no secrets, customer data or private references.