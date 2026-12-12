# AXTRELIA foundation documents

Status: **draft 0.1, 2026-12-12.** First pass. Backend work has started (see 09), the slice screens are drawn (see 11) and the name has not been cleared.

## How to read the claims

Every non-obvious statement carries one tag:

| Tag | Meaning |
|---|---|
| `[verified]` | A page was opened and read, or the behaviour was run. Source in the note under [research/](research/) |
| `[rec]` | Architectural recommendation. A judgment, open to challenge |
| `[assume]` | Assumption about users, load or market. Needs validation |
| `[poc]` | Needs a proof of concept before it is relied on |
| `[unverified]` | Seen in a snippet or recalled from memory, not read |

No performance number, certification, provider limit or compatibility claim in these docs is verified unless tagged `[verified]`.

## Index

| Doc | Content |
|---|---|
| [00-assessment.md](00-assessment.md) | Challenges to the brief, risks, what this pass did and did not do |
| [01-prd.md](01-prd.md) | Personas, use cases, requirements, MVP scope, roadmap |
| [02-architecture.md](02-architecture.md) | Control and data plane, modules, repo layout, deployment models, edge |
| [03-adrs.md](03-adrs.md) | Architecture decision records, ADR-001 to ADR-012 |
| [04-tenancy-rbac.md](04-tenancy-rbac.md) | Hierarchy, isolation, roles, permission matrix, negative tests |
| [05-plugin-contracts.md](05-plugin-contracts.md) | Connector and notification provider manifests, traits, conformance |
| [06-data-model.md](06-data-model.md) | Entities, core DDL, isolation, retention |
| [07-api-conventions.md](07-api-conventions.md) | Envelopes, errors, pagination, idempotency, sample contracts |
| [08-security-baseline.md](08-security-baseline.md) | OWASP Top 10:2025 mapping, ASVS approach, industrial safety, SSDLC |
| [09-implementation-plan.md](09-implementation-plan.md) | Milestones, first vertical slice, acceptance criteria |
| [10-open-items.md](10-open-items.md) | Decisions the owner must make, spikes, blocked work |
| [11-ui-screens.md](11-ui-screens.md) | Screens of the first slice: routes, permissions, API calls, behaviour |
| [12-demo.md](12-demo.md) | The first slice step by step: device, workflow, ticket and chat |

Research trail: [research/](research/).
