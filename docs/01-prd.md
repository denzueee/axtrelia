# 01 - Product requirements (draft)

## Positioning

"Connect Everything. Orchestrate Anything." `[assume]` Working hypothesis: AXTRELIA lets a facility or industrial operator connect OT devices to enterprise systems through visual, auditable, tenant-isolated workflows, with an edge runtime for private networks.

Differentiation hypothesis to validate, not a finding:

| Axis | Generic workflow tools | Industrial gateways | AXTRELIA hypothesis |
|---|---|---|---|
| OT protocol depth | Weak (add-ons) | Strong | Medium, plugin-based |
| Enterprise API and notification breadth | Strong | Weak | Medium |
| Multi-tenant governance and audit | Varies | Weak | Strong by design |
| Edge with offline policy | Rare | Common | Required |
| Safe write control | None | Vendor-specific | Policy-driven, off by default |

Product names in the earlier brief (n8n, Node-RED, ThingsBoard and others) are comparison targets. Their features, licences and prices are `[unverified]` here and must be researched before any public claim.

## Personas

| Persona | Goal | Main screens |
|---|---|---|
| Facility Operator | Watch devices, acknowledge alerts | Dashboard, alerts, incidents |
| Integration Developer | Build connections and workflows | Connections, designer, tests |
| Organization Admin | Members, roles, policies | Team and access, security |
| Security Administrator / Auditor | Review access, secrets, audit | Security, audit logs |
| Platform Operator (AXTRELIA staff) | Run the platform | Admin console (out of MVP UI) |

## Use cases (MVP)

- **UC1** Modbus temperature above threshold creates a CRM ticket and sends a Telegram message.
- **UC2** CRM webhook is validated, a PostgreSQL audit row is written, a second workflow runs, a Discord message is sent.
- **UC3** Several sources are mapped to the canonical model and read through one AXTRELIA API.

## Functional requirements (MVP, numbered for traceability)

| ID | Requirement |
|---|---|
| FR-01 | Register, verify email, sign in through an OIDC provider, with MFA from the provider |
| FR-02 | Create organization, workspace, project, environment; invite members; assign roles |
| FR-03 | Custom roles built from the fixed permission catalogue (04) |
| FR-04 | Connector catalogue with manifests; install a connector per organization |
| FR-05 | Create, test and save connections from schema-driven forms; errors classified (05) |
| FR-06 | Secrets stored encrypted, never returned after save |
| FR-07 | Asset and device registry with data points and Modbus register mappings |
| FR-08 | Read-only Modbus TCP polling at the edge or cloud runtime |
| FR-09 | Canonical event envelope with raw payload retained |
| FR-10 | Visual workflow designer: trigger, REST, Modbus read, PostgreSQL, condition, mapping, notification |
| FR-11 | Workflow validation, node test, full test with sample data, execution history with node input and output |
| FR-12 | Workflow versions; publish to staging and production with approval |
| FR-13 | Notification providers Telegram, Discord, SMTP, webhook; per-organization config from schema |
| FR-14 | Alert rules with dedup, cooldown, acknowledgement; delivery states per 05 |
| FR-15 | Audit log of every security-relevant action, queryable |
| FR-16 | Read-only published API over canonical data with API keys |
| FR-17 | Metrics, logs and traces correlated by execution and request IDs |

## Non-functional requirements

Targets need a workload model first. None is invented here.

| ID | Requirement | Measure |
|---|---|---|
| NFR-01 | Tenant isolation | Negative test suite passes in CI; zero cross-tenant reads |
| NFR-02 | Every mutating API call is authorized server-side and audited | Test per endpoint |
| NFR-03 | No secret value in logs, responses or frontend | Secret-scan and response tests |
| NFR-04 | Workflow execution is at-least-once with idempotent side effects | Chaos test: kill runtime mid-run |
| NFR-05 | Edge buffers events during outage and syncs without duplicates | Outage test with duplicate check |
| NFR-06 | New connector or provider needs no change outside its crate and one registration line | Conformance suite and repo diff check |
| NFR-07 | Accessibility target WCAG 2.2 AA `[assume]` | Automated plus manual audit |

## MVP scope

In: FR-01 to FR-17 limited to Modbus TCP, REST, PostgreSQL, Telegram, Discord, SMTP, webhook, GraphQL read API, cloud control plane, one cloud runtime, edge runtime in late MVP.

Out: writes to devices, SAML, SOAP, gRPC, OPC UA, BACnet, WhatsApp, billing, multi-region, marketplace for third parties, custom code nodes.

## Roadmap

The brief's phases 0 to 6 stand, with two changes: **edge runtime moves before API management**, and **device writes get their own phase after Phase 5**. See 09-implementation-plan.md.

## Open product questions

Pricing model, target customer segment, regional data residency, and the self-hosted licence are undecided. They are owner decisions, listed in 10.
