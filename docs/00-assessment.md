# 00 - Assessment of the brief

## What this pass covers

Foundation documents (01 to 10). Owner choice on 2026-12-12: "Foundation docs", research "targeted, inline".

Not done, on purpose:

- Full competitor and market research (Part 4). The matrix in 01-prd.md is a hypothesis list, not a finding.
- Brand work in FigCraft, domain, trademark and package-name checks. Searching the name sends it to third parties, so it needs the owner's yes. See 10-open-items.md.
- Any of the 40+ UI screens, the clickable prototype, or implementation code.

## Challenges to the brief

1. **Scope is several years of work for a large team.** The brief lists about 25 connector types, 15 notification providers, a workflow engine, API management, a design system, edge runtime and a full security programme. A small team that builds all of it in parallel ships nothing. `[rec]` Build the first vertical slice (Modbus to workflow to REST to Telegram) and let it decide the contracts.
2. **"Combine five product categories" is not a moat by itself.** The differentiator worth testing is narrower: *safe, auditable bridging between OT and enterprise systems with tenant isolation and edge operation*. Generic workflow, API management and notification features are table stakes that mature products already ship. `[assume]` OT-to-IT teams in building and facility management pay for this. Validate with five interviews before building API management.
3. **API management does not belong in the MVP.** Exposing unified APIs (Scenario 3) is useful, but a full catalogue, consumer, rate-limit and analytics product is a separate product. `[rec]` MVP ships one thing: a published read-only GraphQL or REST view over canonical data, with API keys.
4. **Custom workflow engine vs Temporal-style durable execution.** A product that must run offline on an edge box needs a small engine it controls. `[rec]` Build a minimal durable engine on PostgreSQL for the control plane and SQLite on the edge, with a deliberately small node set. Flag `[poc]`: crash recovery, idempotency and replay. Whether Temporal's Rust SDK is production-ready is `[unverified]`; check before ruling it out.
5. **Industrial writes are the highest-liability feature.** `[rec]` Writes are off in the MVP. Read-only monitoring ships first. Writes arrive with allowlists, approval and audit in a later phase, after a safety review. The product states it is not a safety system.
6. **Plugin isolation is a real cost.** Native dynamic plugins in the main process are rejected. See ADR-005.
7. **WhatsApp Business has template and messaging-window rules and per-message pricing.** `[unverified]` Treat it as a later provider. MVP providers: Telegram, Discord, SMTP, generic webhook.
8. **Kubernetes is not required.** `[rec]` Cloud MVP runs as two container types on a managed container service plus managed PostgreSQL. Self-hosted runs with Docker Compose. Revisit Kubernetes when there are more than a few services to schedule.
9. **Identity.** `[rec]` Do not build it. Use an OIDC provider. Pick an off-the-shelf OIDC provider in a spike (self-hosted or managed) and keep the integration behind a small trait so it can be swapped.
10. **Compliance language.** The docs say "aligned with" or "mapped to". Nothing here claims a certification.

## Principal risks

| # | Risk | Likelihood | Impact | Response |
|---|---|---|---|---|
| R1 | Scope creep into every connector | High | High | Slice-first plan, connector admission rule (09) |
| R2 | Cross-tenant data leak | Medium | Critical | RLS plus application checks plus negative tests in CI |
| R3 | Unsafe device write | Low if writes stay off | Critical | Writes off until phase 5, approvals, allowlists |
| R4 | Workflow engine correctness (duplicates, lost state) | Medium | High | Idempotency keys, outbox, chaos tests |
| R5 | FigCraft alpha stability for large design work | Medium | Medium | 1-day spike before committing to the full prototype |
| R6 | Name conflict discovered late | Unknown | Medium | Run the clearance check before any public use |
| R7 | Plugin sandbox escape | Low | High | WASM or process isolation for third parties; none in MVP |
| R8 | Telemetry volume overwhelms PostgreSQL | Medium | Medium | Partitioned telemetry tables, retention, switch trigger defined in 02 |
