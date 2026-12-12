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
| `backend/` | Rust workspace: `shared-kernel`, `auth` (OIDC token verification), `authz`, `connector-sdk` (plugin contract and conformance suite), `net-guard` (outbound address policy and HTTP client), `connectors/rest`, `connectors/modbus-tcp` (read-only), `connectors/telegram` and `connectors/discord` (notification providers), `modbus-sim` (a Modbus device in memory for tests and the demonstration), `secrets` (envelope encryption), `connections` (configured connections and their credentials), `devices` (assets and data points), `workflows` (definitions, the canonical event, and durable runs), `notifications` (the record of messages sent), `edge-protocol` (the signed messages between the control plane and a runtime), `runtimes` (runtimes, bundles and readings in PostgreSQL), `edge-runtime` (the `axtrelia-edge` program that runs next to the devices), `shared-infra` (database helpers), `audit` (the trail, written and read), `tenancy` (users, memberships, organizations, hierarchy), `control-api`, `test-support` (PostgreSQL test harness), SQL migrations |
| `compose.yaml`, `infra/` | Local PostgreSQL and its role setup for development |
| `frontend/` | The web app (React, TypeScript): sign-in, onboarding, connections, devices, workflows, runs, deployments, notifications, runtimes, members, the audit log, settings and a workflow designer so far |
| `design/` | Design tokens and the mockup of the web app; see [docs/11-ui-screens.md](docs/11-ui-screens.md) |

## Development

Requirements: Rust (version pinned in `rust-toolchain.toml`) and Docker. The web app also needs Node 24 and pnpm (version pinned in `frontend/package.json`).

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features   # integration tests start PostgreSQL in Docker
cargo test -p control-api --test e2e_keycloak -- --ignored   # sign-in against a real Keycloak
```

Run the service locally:

```sh
docker compose --profile idp up -d --wait   # PostgreSQL and a development Keycloak (first start takes a few minutes)
export MIGRATION_DATABASE_URL=postgres://postgres:postgres@127.0.0.1:20052/axtrelia   # owner role, migrations only
export DATABASE_URL=postgres://axtrelia_user:axtrelia_dev@127.0.0.1:20052/axtrelia    # restricted role the service uses
export AUTH_ISSUER=http://127.0.0.1:20054/realms/axtrelia-dev   # expected `iss` of access tokens
export AUTH_AUDIENCE=axtrelia-api                               # expected `aud` of access tokens
export AUTH_JWKS_FILE=./jwks.json                               # the provider's public signing keys
curl -fsS -o jwks.json "$AUTH_ISSUER/protocol/openid-connect/certs"
export SECRET_KEY_FILE=./secrets.key   # master keys for stored credentials
[ -s secrets.key ] || (umask 077 && cargo run -q -p control-api -- keygen dev-1 > secrets.key)
export ALLOW_PRIVATE_EGRESS=true       # lets connectors reach targets on your own network
export SIGNING_KEY_FILE=./signing.key  # signs the bundles edge runtimes run; optional until you add a runtime
[ -s signing.key ] || (umask 077 && cargo run -q -p control-api -- signing-key > signing.key)
# export TELEGRAM_API_ADDR=127.0.0.1:20090   # optional: a Bot API server on a private address, for a self-hosted one or a test
cargo run -p control-api -- migrate
cargo run -p control-api
```

In a second terminal, sign in as the development user and call the API (needs `curl` and `jq`):

```sh
AUTH_ISSUER=http://127.0.0.1:20054/realms/axtrelia-dev
TOKEN=$(curl -fsS "$AUTH_ISSUER/protocol/openid-connect/token" -d grant_type=password \
  -d client_id=axtrelia-dev-cli -d username=ada -d password=ada-dev-only | jq -r .access_token)
curl -sS http://127.0.0.1:20080/api/v1/me -H "Authorization: Bearer $TOKEN"
```

Recreating the Keycloak container makes new signing keys: download `jwks.json` again and restart the service. The realm in `infra/keycloak` has a known password and allows password sign-in from the command line. It is for a laptop only.

The service refuses to start if `DATABASE_URL` points at a superuser or a role that bypasses row-level security, because that would silently disable tenant isolation. Health endpoints: `/healthz` (liveness) and `/readyz` (database reachable, bounded by a 2 second timeout).

### Web app

With the identity provider and the service running as above:

```sh
cd frontend
pnpm install
pnpm dev        # http://127.0.0.1:20081, sign in as ada / ada-dev-only
```

The development server forwards `/api` and `/runtime` to `http://127.0.0.1:20080`; set `API_URL` for another address. Settings of an installation are in `frontend/public/config.json`, and [docs/11-ui-screens.md](docs/11-ui-screens.md) says how to serve the built files.

```sh
pnpm lint && pnpm typecheck && pnpm test && pnpm build
pnpm exec playwright install chromium   # once
pnpm e2e        # browser against the real service; needs `docker compose --profile idp up -d --wait`
```

`pnpm e2e` starts the service and the built app itself, so stop your own copies first. It leaves its test organizations in the development database.

### Edge runtimes

A runtime sits next to your devices and sends readings to the service, and keeps them safe while the network is down. Add one in the app (Operate, Runtimes): the screen shows a command, once. On the device:

```sh
export AXTRELIA_EDGE_DIR=/var/lib/axtrelia-edge     # the runtime's key, bundles and buffer
cargo run -p edge-runtime --bin axtrelia-edge -- enrol --control https://your-axtrelia.example --token axe1....
cargo run -p edge-runtime --bin axtrelia-edge -- run
```

The device only calls out; nothing needs to reach it. The address must serve `/runtime/` as well as `/api/`. The runtime makes its own key and keeps it in `identity.key`, which only its owner should be able to read. It runs only a bundle that the service signed for it, and does not yet run workflows or use connections that need credentials; [the note](docs/research/2026-12-13-edge-signing.md) lists what is left out.

### Stored credentials and connector reach

Credentials of connections are encrypted with the master keys in `SECRET_KEY_FILE`; the service does not start without it. `control-api keygen <id>` prints one new key line. The first line of the file encrypts new values and the others only decrypt, so to rotate, add a line on top and restart. Do not delete an old line: values written under it would become unreadable. Keep the file apart from database backups and lose neither; [docs/08-security-baseline.md](docs/08-security-baseline.md) has the details.

Connectors reach public addresses only. `ALLOW_PRIVATE_EGRESS=true` also opens private networks, for every organization of the installation, so switch it on only where all of them are trusted with that network. Loopback, link-local and cloud metadata addresses stay closed.

### Authentication

Users sign in with an OpenID Connect provider; AXTRELIA stores no passwords. The API accepts `Authorization: Bearer <access token>` and verifies the signature (RS256, ES256 or EdDSA), the key id, issuer, audience and expiry. Save the provider's JWKS document (its `jwks_uri`) into `AUTH_JWKS_FILE`. Keys are read once at startup, so restart the service after the provider rotates them; automatic refresh is not built yet.

Any provider works if its access tokens are JWTs with one of those algorithms. `AUTH_AUDIENCE` must name the API, never a client id: ID tokens are addressed to the client and would be accepted as access tokens. Keycloak is the tested reference ([comparison](docs/research/2026-12-12-idp-comparison.md)).

| Endpoint | Returns |
|---|---|
| `GET /api/v1/me` | The caller and its organization memberships. The user record is created on first sign-in |
| `POST /api/v1/organizations` | A new organization; the caller becomes its owner |
| `GET /api/v1/organizations/{org}` | The organization |
| `GET /api/v1/organizations/{org}/connectors` | The connectors (REST, Modbus TCP), with the schemas a settings form is drawn from |
| `GET`, `POST /api/v1/organizations/{org}/members` | List members, or add a user by id |
| `POST /api/v1/organizations/{org}/members/{member}/status` | Suspend or reactivate |
| `POST /api/v1/organizations/{org}/members/{member}/role-bindings`, `DELETE .../{binding}` | Grant or revoke a role |
| `GET`, `POST /api/v1/organizations/{org}/workspaces` | List or create workspaces |
| `GET`, `POST /api/v1/organizations/{org}/workspaces/{ws}/projects` | List or create projects |
| `GET`, `POST /api/v1/organizations/{org}/projects/{project}/environments` | List or create environments |
| `GET`, `POST .../environments/{env}/connections` | List or create connections. Credentials are stored encrypted and never returned |
| `GET`, `PATCH`, `DELETE .../connections/{connection}` | Read, change or remove one. New settings need the credentials again |
| `POST .../connections/test`, `POST .../connections/{connection}/test` | Test settings before saving them, or a stored connection |
| `GET`, `POST .../environments/{env}/assets`, `PATCH`, `DELETE .../assets/{asset}` | The machines or systems you watch |
| `GET`, `POST .../environments/{env}/data-points`, `PATCH`, `DELETE .../data-points/{point}` | The values read from an asset, each through a connection and one read operation |
| `POST .../data-points/{point}/read` | Read one data point now; the reading is audited |
| `GET`, `POST .../projects/{project}/workflows`, `GET`, `PATCH`, `DELETE .../workflows/{workflow}` | Workflows; one is saved only if its definition can run |
| `GET`, `POST .../workflows/{workflow}/versions` | Versions kept from a workflow's draft; they never change |
| `GET`, `POST .../environments/{env}/deployments`, `POST .../deployments/{id}/approve`, `.../reject`, `.../rollback` | What runs in an environment. Production waits for a second person; a rollback puts the version before back |
| `POST .../environments/{env}/workflows/{workflow}/run` | Start a run; the same `idempotency_key` is the same run |
| `GET .../environments/{env}/executions`, `GET .../executions/{execution}` | Runs, newest first, and one with every step |
| `GET .../environments/{env}/deliveries`, `POST .../environments/{env}/notifications/test` | The messages sent through channels, and a test message through one (a channel is a connection of Telegram or Discord) |

Nobody can grant or remove access they do not hold, or change their own. Lists contain only what the caller can see, and anything outside the caller's organizations is `404`. The full rules are in [docs/07-api-conventions.md](docs/07-api-conventions.md).

The first slice, step by step, is in [docs/12-demo.md](docs/12-demo.md).

See [CONTRIBUTING.md](CONTRIBUTING.md) for branching, commit and review rules.

## License

Not decided yet. Until a license file is added, all rights are reserved.