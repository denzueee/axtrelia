# Spike 2: which OpenID Connect provider

Date: 2026-12-12. Question: which provider should AXTRELIA be developed and tested against, and what does a provider have to do for its tokens to be accepted?

## Answer

AXTRELIA stays provider-independent. **Keycloak is the reference provider** for development and CI `[rec]`: its whole server is Apache-2.0, and its tokens were proven against our verifier by a test that runs in CI.

A provider works with AXTRELIA when it issues **access tokens that are JWTs**, signed with **RS256, ES256 or EdDSA** under a published key id, with an **audience dedicated to the AXTRELIA API**.

## Comparison

| | Keycloak | ZITADEL | authentik |
|---|---|---|---|
| Server licence | Apache-2.0 `[verified]` S1 | AGPL-3.0 from v3; protobuf definitions and SDKs stay Apache-2.0 `[verified]` S3 | MIT, except `authentik/enterprise/` under its own licence `[verified]` S6 |
| Setting needed for our verifier | Audience mapper (run here) | JWT access tokens: the default token type is opaque `[verified]` S4 | A signing key on the provider: without one it signs with HS256 and the client secret `[verified]` S7 |
| `aud` of access tokens | What the mapper adds (run here) | Client ids and the project id by default `[verified]` S5 | Not described on the page read `[unverified]` |
| Tested against AXTRELIA | yes | no | no |

Neither ZITADEL's default opaque tokens nor HS256 tokens from authentik without a signing key can pass: the verifier takes asymmetric JWTs only, by design. Opaque tokens get `401`. What authentik publishes as JWKS without a signing key was not checked; if it has no asymmetric key, AXTRELIA refuses to start `[unverified]`.

Keycloak documents 1250 MB of memory per pod as the base figure, including realm caches and 10,000 sessions `[verified]` S2. No memory figure was read for the other two, so this is not a comparison.

## What was run

Keycloak 26.8.2 in development mode with the realm in `infra/keycloak`, on Windows with Docker 29.7.2. The test is `backend/crates/control-api/tests/e2e_keycloak.rs`.

| Check | Result |
|---|---|
| Issuer and `jwks_uri` from the discovery document, JWKS loaded as published | loaded; the non-signing key is skipped |
| Access token from a client with the audience mapper | RS256, `aud` is `axtrelia-api`, `GET /api/v1/me` returns 200 with the user's name |
| ID token of the same sign-in | 401 |
| Refresh token of the same sign-in | 401 |
| Access token from a client without the mapper | 401 |

## Trap to avoid

`AUTH_AUDIENCE` must name the API, never a client id. An ID token is addressed to the client and signed with the same keys, so with a client id as audience it would pass as an access token.

## Not covered

ZITADEL and authentik were not run. MFA, account recovery, SAML, user provisioning, upgrades and operating cost were not compared. How to switch ZITADEL to JWT access tokens was not found in the pages read.

## Sources

Read on 2026-12-12.

| Id | Page |
|---|---|
| S1 | <https://raw.githubusercontent.com/keycloak/keycloak/main/LICENSE.txt> |
| S2 | <https://www.keycloak.org/high-availability/multi-cluster/concepts-memory-and-cpu-sizing> |
| S3 | <https://help.zitadel.com/zitadel-licensing-faqs> |
| S4 | <https://zitadel.com/docs/concepts/knowledge/opaque-tokens> |
| S5 | <https://zitadel.com/docs/apis/openidoauth/claims> |
| S6 | <https://raw.githubusercontent.com/goauthentik/authentik/main/LICENSE> |
| S7 | <https://docs.goauthentik.io/add-secure-apps/providers/oauth2/> |
