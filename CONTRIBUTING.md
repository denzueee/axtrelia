# Contributing

Design and decisions live in `docs/` (start at [docs/README.md](docs/README.md)). Contracts are version 0 until the first vertical slice proves them. A change to a screen is made in the sources under `design/` and rebuilt, as [design/README.md](design/README.md) describes.

## Workflow

- Branches: `main` holds released versions, `develop` is where work integrates. Never push to either directly. Work on a branch from `develop` named `<type>/<short-description>`, for example `feat/workflow-engine` or `fix/rls-policy`.
- Keep changes small and focused: one concern per pull request, commits that build and pass tests on their own.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/): `type(scope): summary` in the imperative mood, under 72 characters, with a body that explains why. Types: `feat`, `fix`, `docs`, `test`, `refactor`, `perf`, `build`, `ci`, `chore`.
- Open a pull request against `develop` with a summary, what changed, how it was verified and what is not covered. Review it, and merge only when CI is green (squash merge, delete the branch). Releases are a pull request from `develop` to `main` merged with a merge commit, then tagged `vX.Y.Z`.
- Record user-visible changes in `CHANGELOG.md` under `Unreleased`.
- Update the matching documentation in the same pull request: the docs in `docs/` for any contract or decision, this file for any workflow rule, and the README when layout or commands change.

## Checks

- Rust, same as CI: `cargo fmt --all --check && cargo clippy --workspace --all-targets --all-features -- -D warnings && cargo test --workspace --all-features`
- Integration tests start PostgreSQL through testcontainers, so Docker must be running. Use `test_support::TestDb` (dev-dependency): it applies the migrations as an owner role and hands back a pool for the restricted application role, so row-level security is really exercised.
- Sign-in against a real provider: `cargo test -p control-api --test e2e_keycloak -- --ignored`. CI runs it as its own job. Run it when token verification or `infra/keycloak` changes. The Keycloak version is pinned in both `compose.yaml` and `test-support`.
- Local database for manual work: `docker compose up -d postgres`. Add `--profile idp` for a development identity provider.
- Web app, in `frontend/`: `pnpm lint && pnpm typecheck && pnpm test && pnpm build`. End-to-end, with the compose stack up: `pnpm e2e`. It drives a real browser through the real service and scans each screen for accessibility problems in both themes; a new screen joins that journey.
- Versions in `frontend/package.json` are exact. Change one on purpose, with the lockfile in the same commit.

## Tests

A change is not done without the levels that apply to it: unit tests, integration tests against a real PostgreSQL (no database mocks), and end-to-end tests through the HTTP API and the browser. Authorization and tenant isolation need negative tests (`docs/04-tenancy-rbac.md`, N-01 to N-10).

## Rules

- `organization_id` comes from the credential, never from the request. Every tenant table has it and a forced row-level-security policy.
- Connectors and notification providers are independent crates implementing the SDK traits and passing the conformance suite. Protocol logic stays inside its crate.
- No `unwrap`, `expect` or `panic` outside tests. No secret in logs, responses or the frontend.
- Device writes stay disabled until approval, allowlist and audit are built.
- Migrations live in `backend/migrations`, one per change, as a pair `NNNN_name.up.sql` and `NNNN_name.down.sql` (sqlx requires every migration to be reversible once one is). Never edit a migration that has been applied elsewhere. The app never migrates itself on start; run `control-api migrate` with an owner role.
- This repository is public: no secrets, customer data or private references.