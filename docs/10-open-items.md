# 10 - Open items and owner decisions

## Needs the owner

| # | Decision | Why it matters | Default if silent |
|---|---|---|---|
| 1 | Accept or change ADR-001 to ADR-012 | Everything after depends on them | Accepted on 2026-12-12 ("gass semua"), tests required at every level |
| 2 | Clear the name before any public use: domain, WIPO, DJKI, package registries, social handles | A search sends the name to third parties and is outward-facing; the owner must agree first | Not run |
| 3 | Brand and UI design in FigCraft (logo, design system, ~40 screens, prototype) | Large effort; FigCraft is early alpha `[verified]` | Slice screens, tokens and a provisional mark done; the owner should review them ([11](11-ui-screens.md)) |
| 4 | Full competitor and market research | Needed before external positioning claims; big research, ask for the option (here, researcher agent, several models) | Not started; positioning stays hypothesis |
| 5 | Public remote: owner, repository name, and the git identity used for commits | Commit history in a public repo shows author name and email permanently; a GitHub noreply address avoids that | Done: public repository on GitHub, commits use a noreply address |
| 6 | Licence of the public repository (MIT, Apache-2.0, AGPL, source-available) | A public repo with no licence grants no rights; the choice shapes the business model | Undecided, `Cargo.toml` says UNLICENSED |
| 7 | Target customer, pricing model, data residency, self-hosted licence | Shapes tenancy, retention and packaging | Undecided |
| 8 | Cost model | Needs a workload model: devices, poll rate, executions per day, retention | Not produced |
| 9 | Who may create organizations, and how many | Any signed-in user can create any number today, which invites abuse on a public deployment | Unlimited; add a quota or an operator approval before hosting it |
| 10 | How people join an organization | Today an admin adds an existing user by the id the person reads from `GET /me`, without that person's consent. Invitations need verified email and a delivery channel | Add by id until invitations are designed |
| 11 | Which identity provider a hosted deployment runs | Operating cost, MFA and account recovery were not compared; bundling one in a product makes its licence matter | Keycloak, the tested reference ([note](research/2026-12-12-idp-comparison.md)) |

## Recorded without asking (M9)

- Credentials are not sent to edge runtimes, so a connection that has some cannot be used there. Delivering a secret needs encryption to the runtime's key.
- Workflows are in the bundle but a runtime does not run them. There is no trigger or schedule in the cloud engine either.
- The control plane's signing key is a file. A key service, rotation of that key and a way for runtimes to move to a new one are not built.
- No retention for `runtime_readings`, and no screen to chart them; both wait for the workload model (item 8).
- The runtime pins the control plane's key at enrolment from the first answer. `axtrelia-edge enrol` therefore refuses an address that is not `https://`, except for this machine; `--allow-http` is for a network that is trusted all the way. A captured signed request can be replayed inside its five-minute window: readings and bundle fetches are harmless that way, a replayed heartbeat can only make the last-seen time and counters stale. A nonce or a high-water mark on the timestamp would close it.
- The key file of a runtime is made with owner-only permission on Unix; on Windows it has the default permission of its folder, so keep `AXTRELIA_EDGE_DIR` somewhere only the service account reads.

## Not verified in this pass

OWASP API Security Top 10, SAMM, NIST and IEC 62443 content; ASVS requirement text and chapter count; tokio-modbus release cadence; Wasmtime security page and real async-host cost; Temporal Rust SDK maturity; competitor features, licences and prices; notification provider limits (Telegram, Discord, WhatsApp, SMTP, Slack, Teams); MiniJinja safety properties; Cedar, OpenFGA and Casbin fit; FigCraft MCP tool list.

## Environment notes

- This repository is public and independent. It must never contain secrets, customer data, or references to private systems.
- Research notes live in `docs/research/`.
