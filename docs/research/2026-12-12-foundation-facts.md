# Foundation facts (2026-12-12)

Pages below were opened and read on 2026-12-12 unless marked otherwise. Confidence is about what the page says, not about the product built on it.

| # | Claim | Source | Confidence |
|---|---|---|---|
| C1 | OWASP Top 10:2025 lists A01 Broken Access Control, A02 Security Misconfiguration, A03 Software Supply Chain Failures, A04 Cryptographic Failures, A05 Injection, A06 Insecure Design, A07 Authentication Failures, A08 Software or Data Integrity Failures, A09 Security Logging and Alerting Failures, A10 Mishandling of Exceptional Conditions | https://top10.owasp.org/2025 | high |
| C2 | That page does not label the release final or draft | same | medium |
| C3 | ASVS latest stable is 5.0.0 (May 2025). Requirement ids are `<chapter>.<section>.<requirement>`; cite as `v5.0.0-1.2.5`. Next target 5.0.1 | https://github.com/OWASP/ASVS | high |
| C4 | ASVS 5.0.0 has 17 chapters | search snippet only, not opened | unverified |
| C5 | Wasmtime lists `component-model` and `component-model-async` as Tier 1, with a CVE and security-release commitment for Tier 1 | https://docs.wasmtime.dev/stability-tiers.html | high |
| C6 | WASI 0.2 maps to the Tier 1 `wasi-*` proposals. The page never says "wasip2" | same | low (inference) |
| C7 | The stability page makes no explicit sandbox guarantee. The separate security page was not read | same | medium |
| C8 | tokio-modbus supports Modbus TCP and RTU, a default TCP client and a TCP server, under MIT/Apache-2.0, with no maintenance notice on the README. Release and commit dates were not shown | https://github.com/slowtec/tokio-modbus | medium |
| C9 | FigCraft 0.20.0 is labelled early alpha, free and open source, with a CLI, a JSON control channel and an MCP server claimed | https://www.getartcraft.com/apps/figcraft | medium (vendor page) |
| C10 | `figcraft-cli 0.20.0` runs on this Windows machine with `run`, `export`, `render`, `convert` and `mcp` (stdio) commands | local `--help` output | high |
| C11 | The vendor page lists the CLI download for macOS only, while a Windows build is installed | page and local install | high |

## Searches that gave snippets only (not sources)

- OWASP Top 10:2025 release status: sources disagree on "final" timing (a November 2025 news report says final list with preview write-up; another says January 2026). Not opened.
- ASVS chapter count and requirement totals (345 or about 350): not opened.
- WASM component model plugin systems: tutorials and third-party posts say Rust support is the most mature and async hosts need extra work. Not opened. Lead for a proof of concept only.

## Open

tokio-modbus release cadence; ASVS chapter count and requirement text; Wasmtime security guarantees and async-host cost; FigCraft MCP tool list and stability.