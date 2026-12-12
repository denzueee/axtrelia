# Edge signing: the algorithm and where the key lives

Date: 2026-12-13. Question: what signs the bundles a control plane gives an edge runtime, and the requests a runtime makes, and where do the keys live. This closes spike 6 of [09](../09-implementation-plan.md).

## Status: partly unverified `[unverified]`

What follows about Ed25519 comes from memory of RFC 8032 and from reading the `ed25519-dalek` crate's own manifest and source in the local cargo registry. The RFC and the vendor pages of cloud key services were not opened. Nothing here claims that any cloud key service signs with Ed25519; that was not checked and decides nothing yet.

## Decision

- **Ed25519**, through `ed25519-dalek` 3.0.0 (features `fast` and `zeroize`; this version has no `std` feature). Both ends are code we own, so no external signing service has to agree with us. The earlier note in 02 said not to assume Ed25519 support from a key service: that applies to a key service, and none is used.
- Keys and signatures are fixed size (32 and 64 bytes), signing is deterministic, and there is no padding or encoding choice that two implementations could do differently. That is why it was picked over ECDSA.
- **Two separate pairs.** The control plane has one pair that signs bundles. Each runtime has its own, made on the device, whose private half never leaves it; the control plane stores only the public half, 32 bytes, at enrolment.
- **Domain separation.** A bundle is signed over `axtrelia-bundle-v1\n` plus its exact text, and a request over `axtrelia-request-v1` plus method, path, timestamp, organization, runtime and the SHA-256 of the body. A signature made for one purpose cannot be replayed as the other.
- **What a bundle signature does not give.** A bundle is checked against the signature, the target (organization, environment, runtime) and a sequence that never goes back. A person with the control plane key can still sign anything: the key's custody is the trust.
- **Weak keys refused.** A public key of small order verifies signatures for many messages, so enrolment refuses one (`is_weak`), with a test that tries the identity point and a point that is not on the curve.
- **Requests, not a certificate.** The design in 02 had an outbound mTLS stream with short-lived certificates. What is built signs each request instead (a five-minute clock window, a runtime id, a signature over the body). It needs no certificate authority and works through any HTTPS proxy. What it lacks compared with mTLS: it does not authenticate the control plane to the runtime on its own (the runtime pins the control plane's public key at enrolment and checks each bundle against it, but it trusts whatever address answers for everything else, so the address must be HTTPS), and there is no certificate rotation to schedule. Moving to mTLS later does not change the bundle format.

## Key custody

- Control plane: a file named by `SIGNING_KEY_FILE`, made by `control-api signing-key`. Without it, enrolment and bundles answer `503`. A key service or hardware module is the next step up and is where the algorithm support of that service has to be checked first.
- Runtime: `identity.key` in the runtime's folder, made on first start, readable by the owner only on Unix. The file is not encrypted: anyone who can read it is that runtime. An OS keystore or a TPM is not used yet.
- Losing the control plane key means every runtime must enrol again with a new key, since each pins the old one. That is a decision for an operator, and there is no rotation procedure yet.

## What was left out

- Credentials are not sent to runtimes. A connection that has credentials is listed in the bundle with `has_credentials: true` and the runtime reports that it cannot use it. Sending a secret to a runtime needs encryption to that runtime's key, which needs a key agreement step not built here.
- Workflows travel in the bundle and are verified, but a runtime does not run them: no trigger or schedule exists in the cloud either, and the engine is tied to PostgreSQL.
- Readings kept on the control plane are not trimmed. Retention waits for the workload model (see 10).
