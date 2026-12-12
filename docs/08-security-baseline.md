# 08 - Security baseline

Design alignment only. No certification or compliance is claimed. Control states use four words: **designed**, **implemented**, **verified** (test evidence exists), **certified** (formal). Everything here is *designed*.

## Standards used

| Standard | Version | Status in these docs |
|---|---|---|
| OWASP Top 10 | 2025, ten categories named below `[verified]` (page does not label itself "final") | mapped |
| OWASP ASVS | 5.0.0, May 2025 `[verified]`; cite as `v5.0.0-<chapter>.<section>.<requirement>` `[verified]` | approach only; the traceability matrix needs the official requirement list, not yet read |
| OWASP API Security Top 10, SAMM, NIST SSDF, IEC 62443, NIST SP 800-82 | not read in this pass | `[unverified]`; read before claiming any mapping |

Target level `[rec]`: ASVS Level 2 for the control plane and public API; Level 3 for authorization, secrets and the edge enrolment path. Confirm after reading the requirement list.

## OWASP Top 10:2025 mapping

| ID | Category | AXTRELIA threat | Mitigation | Test |
|---|---|---|---|---|
| A01 | Broken Access Control | cross-tenant read by ID, privilege escalation, SSRF through connections | tenant context from credential, RLS, permission declared per endpoint, 404 on mismatch | N-01 to N-10 in 04 |
| A02 | Security Misconfiguration | permissive CORS, default credentials, verbose errors | strict config validated at start, CSP and security headers, no default secrets, hardened images | config lint, header tests |
| A03 | Software Supply Chain Failures | malicious crate or npm package, tampered plugin or bundle | lockfiles, `cargo-deny`, `cargo-audit`, SBOM, pinned CI actions, signed bundles, plugin allowlist | CI gates, signature-failure test |
| A04 | Cryptographic Failures | plaintext secrets, weak TLS | envelope encryption with KMS, TLS 1.2+ (mTLS for edge), audited libraries only | secret-in-log scan, TLS config test |
| A05 | Injection | SQL, template, command, header injection through connector inputs | SQLx parameter binding, sandboxed templates, no shell nodes, schema validation | fuzz and injection suites |
| A06 | Insecure Design | writes to devices without approval, unbounded workflows | threat model per module, write policy guard, loop and recursion limits, quotas | design review checklist, limit tests |
| A07 | Authentication Failures | credential stuffing, session fixation | external OIDC IdP with MFA, short tokens, revocation, rate limits | auth flow tests |
| A08 | Software or Data Integrity Failures | forged deployment bundle, unsigned update | signature check and version check before activation, rollback copy | tamper test |
| A09 | Security Logging and Alerting Failures | missing audit of sensitive actions, secrets in logs | append-only audit log, shared redaction layer, alert rules on security events | audit coverage test |
| A10 | Mishandling of Exceptional Conditions | fail-open on error, panic leaks state | typed errors, fail closed on auth and policy errors, no `unwrap` in request paths, timeouts everywhere | fault injection, panic tests |

Each row becomes a work item with owner and evidence when its module is built. Residual risk is recorded then, not guessed now.

## Workflow and plugin security

- No `eval`, shell or arbitrary code node in the MVP. A later code node runs only in a WASM or separate sandbox with CPU, memory and time limits.
- Outbound calls go through one HTTP client with SSRF protection (`net-guard`):
  - loopback, link-local, multicast, reserved, documentation and the known cloud metadata and platform addresses are always closed; IPv6 is closed unless it is global unicast or unique local, and IPv4 written as IPv6 (mapped, NAT64, 6to4) is judged as IPv4;
  - private ranges open only for a connector whose manifest allows private egress (and, once organization policy exists, only when it agrees); traffic that must not cross the internet, such as credentials over plain http, is limited to private addresses;
  - names are filtered inside the resolver the connection dials from, so a later DNS answer cannot slip past; literals in the URL are checked before the request;
  - redirects are returned, not followed; no proxy is used; credentials in a URL are refused; the response size is capped.
  An operator can open single addresses. Adapters that are not HTTP (Modbus, databases) check the same guard before they dial, through `net_guard::connect_tcp`: a host must be a plain name or address, and every address it resolves to is checked. The Modbus connector dials private addresses only, because the protocol has neither sign-in nor encryption.
- Workflow limits: max steps, max depth for sub-workflows, no recursion cycles (checked at publish), per-tenant concurrency and rate quotas.
- Third-party plugins: not in the MVP. See ADR-005.

## Secrets

Never in frontend bundles, logs, workflow definitions, repository files, or API responses. Write-only through the API; the UI shows masked metadata (name, version, last rotated). Rotation creates a new version; the runtime resolves by reference at use time.

Stored form (`secrets` crate): envelope encryption with XChaCha20-Poly1305. Each value has its own random data key, and that key is wrapped by a master key; both layers are bound to the organization, the owning record, the name and the version, so a row moved elsewhere does not open. Master keys are `id:base64` lines in a key file: the first encrypts, the rest only decrypt, so a new key is added on top and values move to it when they are next written. An old key must stay in the file until no stored `key_id` names it; a job that re-wraps the data keys, needed to retire a leaked key, is not built.

Residual risk, until a key management service wraps the data keys: whoever can read the key file and the database can read every secret. The key file must live apart from database backups.

## Industrial safety

- Read-only by default. Writes are disabled in the MVP.
- When enabled later: per-connection allowlist of operations and registers, value range limits, environment restriction, `device.command.write`, second-person approval, full audit, and a global kill switch.
- Offline edge: no remote commands accepted while disconnected; local workflows follow the last approved bundle.
- AXTRELIA does not bypass PLC, BMS or SCADA interlocks and is not a safety instrumented system. This statement appears in product docs and the UI for write features.
- Network position: runtimes sit inside the OT-adjacent network and dial out; devices are never exposed to the internet. IEC 62443 zone and conduit mapping is a later deliverable `[unverified]`.

## SSDLC gates

Per pull request: `cargo fmt`, `clippy -D warnings`, tests, `cargo-deny`, `cargo-audit`, secret scan, ESLint, `tsc`, frontend tests. Per release: container scan, SBOM, API security test run against staging, negative authorization suite, release security review. Tools named in the brief (Semgrep, CodeQL, Trivy, Gitleaks, ZAP) are candidates; pick after checking each tool's licence and fit with the CI. `[unverified]`

## ASVS traceability

The matrix (requirement, component, implementation, test, evidence, status) is created when the official requirement list is read. Rule: only official identifiers in the `v5.0.0-` form; no invented IDs; status stays "designed" until a test passes.

## Documents still to produce

Threat model per module (STRIDE sessions), incident response plan, vulnerability management policy, security test plan, risk register. They follow the architecture review, not this pass.
