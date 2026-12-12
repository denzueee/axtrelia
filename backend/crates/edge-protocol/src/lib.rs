//! What a control plane and an edge runtime say to each other, and how it is signed.
//!
//! Two things are signed, each under its own key and its own domain label, so a signature for
//! one can never pass for the other:
//!
//! - a **bundle**, the configuration a runtime runs, signed by the control plane's key. The
//!   runtime pins the matching public key when it enrols and refuses anything else, anything
//!   made for another runtime, and anything older than what it already runs;
//! - a **request**, signed by the runtime's own key, which never leaves its device. The control
//!   plane knows only the public half. A request is bound to its method, path, body and time,
//!   so it cannot be replayed later or against another route.
//!
//! The algorithm is Ed25519 (RFC 8032), chosen in [the signing note](../../../docs/research/2026-12-13-edge-signing.md).

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, Verifier};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// How far a request's clock may differ from the receiver's, in seconds.
pub const CLOCK_WINDOW: i64 = 300;

const BUNDLE_LABEL: &[u8] = b"axtrelia-bundle-v1\n";
const REQUEST_LABEL: &str = "axtrelia-request-v1";
const SCHEME: &str = "AxtreliaRuntime";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("the system could not make random bytes")]
    NoRandomness,
    #[error("a key is 32 bytes")]
    Malformed,
}

/// A new signing key from the operating system's randomness.
pub fn generate_key() -> Result<SigningKey, KeyError> {
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|_| KeyError::NoRandomness)?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Random text for a one-time secret, safe in a URL or a header.
pub fn random_secret() -> Result<String, KeyError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| KeyError::NoRandomness)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub fn encode_key(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn decode_signing_key(text: &str) -> Result<SigningKey, KeyError> {
    let bytes: [u8; 32] = STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(KeyError::Malformed)?;
    Ok(SigningKey::from_bytes(&bytes))
}

pub fn decode_verifying_key(text: &str) -> Result<VerifyingKey, KeyError> {
    let bytes: [u8; 32] = STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(KeyError::Malformed)?;
    let key = VerifyingKey::from_bytes(&bytes).map_err(|_| KeyError::Malformed)?;
    // A key of small order verifies signatures for many messages; no honest device has one.
    if key.is_weak() {
        return Err(KeyError::Malformed);
    }
    Ok(key)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A short name for a public key, to tell keys apart in logs and screens.
pub fn key_id(key: &VerifyingKey) -> String {
    hex(&Sha256::digest(key.as_bytes())[..8])
}

// ---------------------------------------------------------------------------------------------
// Bundles
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleWorkflow {
    pub name: String,
    pub version: i32,
    pub definition: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleConnection {
    pub name: String,
    pub connector_id: String,
    pub config: Value,
    pub writes: bool,
    /// Credentials are not sent to a runtime yet, so a connection that has some cannot be used
    /// there. The runtime says so instead of trying.
    pub has_credentials: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundlePoint {
    pub name: String,
    pub asset: String,
    pub connection: String,
    pub operation: String,
    pub input: Value,
    pub unit: String,
    pub value_path: String,
}

/// The configuration of one runtime: what it polls and how often, and the workflows that are
/// live in its environment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub organization: String,
    pub environment: String,
    pub runtime: String,
    /// Grows with every bundle issued to this environment; a runtime never goes back.
    pub sequence: i64,
    pub issued_at: String,
    pub poll_seconds: u32,
    pub workflows: Vec<BundleWorkflow>,
    pub connections: Vec<BundleConnection>,
    pub data_points: Vec<BundlePoint>,
}

/// A bundle as it travels: the exact text that was signed, and the signature over it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedBundle {
    pub payload: String,
    pub signature: String,
    pub key_id: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BundleError {
    #[error("the signature does not match")]
    BadSignature,
    #[error("the bundle cannot be read")]
    Malformed,
    #[error("the bundle was made for another runtime")]
    WrongTarget,
    #[error("the bundle is older than the one that runs (have {have}, got {got})")]
    Stale { have: i64, got: i64 },
}

fn bundle_message(payload: &str) -> Vec<u8> {
    [BUNDLE_LABEL, payload.as_bytes()].concat()
}

pub fn sign_bundle(bundle: &Bundle, key: &SigningKey) -> Result<SignedBundle, BundleError> {
    let payload = serde_json::to_string(bundle).map_err(|_| BundleError::Malformed)?;
    let signature = key.sign(&bundle_message(&payload));
    Ok(SignedBundle {
        payload,
        signature: STANDARD.encode(signature.to_bytes()),
        key_id: key_id(&key.verifying_key()),
    })
}

/// Who a bundle must be for, and the sequence the runtime already runs.
pub struct Expect<'a> {
    pub organization: &'a str,
    pub environment: &'a str,
    pub runtime: &'a str,
    pub running: Option<i64>,
}

/// Checks the signature first and reads the payload only after it holds. The same sequence as
/// the one that runs is accepted (it is the same bundle fetched again); an older one is not.
pub fn verify_bundle(
    signed: &SignedBundle,
    key: &VerifyingKey,
    expect: &Expect<'_>,
) -> Result<Bundle, BundleError> {
    let bytes: [u8; 64] = STANDARD
        .decode(&signed.signature)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(BundleError::BadSignature)?;
    key.verify(
        &bundle_message(&signed.payload),
        &Signature::from_bytes(&bytes),
    )
    .map_err(|_| BundleError::BadSignature)?;
    let bundle: Bundle =
        serde_json::from_str(&signed.payload).map_err(|_| BundleError::Malformed)?;
    if bundle.organization != expect.organization
        || bundle.environment != expect.environment
        || bundle.runtime != expect.runtime
    {
        return Err(BundleError::WrongTarget);
    }
    if let Some(have) = expect.running
        && bundle.sequence < have
    {
        return Err(BundleError::Stale {
            have,
            got: bundle.sequence,
        });
    }
    Ok(bundle)
}

// ---------------------------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------------------------

/// What the runtime says about itself in the `Authorization` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestAuth {
    pub organization: String,
    pub runtime: String,
    pub timestamp: i64,
    pub signature: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RequestError {
    #[error("the authorization header cannot be read")]
    Malformed,
    #[error("the request is too old or too new")]
    Clock,
    #[error("the signature does not match")]
    BadSignature,
}

fn request_message(
    method: &str,
    path: &str,
    body: &[u8],
    organization: &str,
    runtime: &str,
    timestamp: i64,
) -> String {
    format!(
        "{REQUEST_LABEL}\n{method}\n{path}\n{timestamp}\n{organization}\n{runtime}\n{}",
        hex(&Sha256::digest(body))
    )
}

/// The value of the `Authorization` header for one request.
pub fn sign_request(
    key: &SigningKey,
    method: &str,
    path: &str,
    body: &[u8],
    organization: &str,
    runtime: &str,
    timestamp: i64,
) -> String {
    let message = request_message(method, path, body, organization, runtime, timestamp);
    let signature = URL_SAFE_NO_PAD.encode(key.sign(message.as_bytes()).to_bytes());
    format!("{SCHEME} org={organization},id={runtime},ts={timestamp},sig={signature}")
}

pub fn parse_authorization(header: &str) -> Result<RequestAuth, RequestError> {
    let rest = header
        .strip_prefix(SCHEME)
        .and_then(|r| r.strip_prefix(' '))
        .ok_or(RequestError::Malformed)?;
    let (mut organization, mut runtime, mut timestamp, mut signature) = (None, None, None, None);
    for part in rest.split(',') {
        match part.split_once('=') {
            Some(("org", v)) => organization = Some(v.to_string()),
            Some(("id", v)) => runtime = Some(v.to_string()),
            Some(("ts", v)) => timestamp = v.parse::<i64>().ok(),
            Some(("sig", v)) => signature = Some(v.to_string()),
            _ => return Err(RequestError::Malformed),
        }
    }
    match (organization, runtime, timestamp, signature) {
        (Some(organization), Some(runtime), Some(timestamp), Some(signature)) => Ok(RequestAuth {
            organization,
            runtime,
            timestamp,
            signature,
        }),
        _ => Err(RequestError::Malformed),
    }
}

/// Checks the clock first, then the signature, which covers the method, the path, the body and
/// who the request says it is from.
pub fn verify_request(
    auth: &RequestAuth,
    key: &VerifyingKey,
    method: &str,
    path: &str,
    body: &[u8],
    now: i64,
) -> Result<(), RequestError> {
    if (now - auth.timestamp).abs() > CLOCK_WINDOW {
        return Err(RequestError::Clock);
    }
    let bytes: [u8; 64] = URL_SAFE_NO_PAD
        .decode(&auth.signature)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(RequestError::BadSignature)?;
    let message = request_message(
        method,
        path,
        body,
        &auth.organization,
        &auth.runtime,
        auth.timestamp,
    );
    key.verify(message.as_bytes(), &Signature::from_bytes(&bytes))
        .map_err(|_| RequestError::BadSignature)
}

// ---------------------------------------------------------------------------------------------
// Enrolment
// ---------------------------------------------------------------------------------------------

/// The one-time token that lets a runtime enrol: where it belongs, and a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrolmentToken {
    pub organization: String,
    pub runtime: String,
    pub secret: String,
}

impl EnrolmentToken {
    pub fn render(&self) -> String {
        format!(
            "axe1.{}.{}.{}",
            self.organization, self.runtime, self.secret
        )
    }

    pub fn parse(text: &str) -> Option<EnrolmentToken> {
        let mut parts = text.trim().split('.');
        let (version, organization, runtime, secret) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if version != "axe1" || parts.next().is_some() || secret.is_empty() {
            return None;
        }
        Some(EnrolmentToken {
            organization: organization.into(),
            runtime: runtime.into(),
            secret: secret.into(),
        })
    }
}

/// The hash kept in place of the secret.
pub fn hash_secret(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnrolRequest {
    pub token: String,
    /// The runtime's public key, base64.
    pub public_key: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct EnrolResponse {
    pub organization: String,
    pub environment: String,
    pub runtime: String,
    /// The control plane's public key, base64. The runtime pins it.
    pub signing_key: String,
}

// ---------------------------------------------------------------------------------------------
// Readings and status
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Made by the runtime for this reading, and stable: sending it again is harmless.
    pub key: String,
    pub data_point: String,
    pub occurred_at: String,
    pub value: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReadingBatch {
    pub readings: Vec<Reading>,
}

/// Most readings in one batch.
pub const MAX_BATCH: usize = 500;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchResult {
    pub stored: u32,
    pub duplicates: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Heartbeat {
    pub bundle_sequence: Option<i64>,
    pub buffered: u32,
    pub dropped: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> SigningKey {
        generate_key().unwrap()
    }

    fn bundle(sequence: i64) -> Bundle {
        Bundle {
            organization: "org_1".into(),
            environment: "env_1".into(),
            runtime: "rtm_1".into(),
            sequence,
            issued_at: "2026-12-13T00:00:00Z".into(),
            poll_seconds: 30,
            workflows: vec![],
            connections: vec![],
            data_points: vec![],
        }
    }

    fn expect(running: Option<i64>) -> Expect<'static> {
        Expect {
            organization: "org_1",
            environment: "env_1",
            runtime: "rtm_1",
            running,
        }
    }

    #[test]
    fn a_signed_bundle_verifies_and_comes_back_whole() {
        let k = key();
        let signed = sign_bundle(&bundle(5), &k).unwrap();
        assert_eq!(
            verify_bundle(&signed, &k.verifying_key(), &expect(None)).unwrap(),
            bundle(5)
        );
        assert_eq!(signed.key_id, key_id(&k.verifying_key()));
    }

    #[test]
    fn a_changed_payload_or_signature_or_key_is_refused() {
        let k = key();
        let signed = sign_bundle(&bundle(5), &k).unwrap();
        let mut payload = signed.clone();
        payload.payload = payload
            .payload
            .replace("\"poll_seconds\":30", "\"poll_seconds\":1");
        let mut signature = signed.clone();
        signature.signature = STANDARD.encode([0u8; 64]);
        let mut garbage = signed.clone();
        garbage.signature = "not base64!".into();
        for bad in [payload, signature, garbage] {
            assert_eq!(
                verify_bundle(&bad, &k.verifying_key(), &expect(None)),
                Err(BundleError::BadSignature)
            );
        }
        assert_eq!(
            verify_bundle(&signed, &key().verifying_key(), &expect(None)),
            Err(BundleError::BadSignature)
        );
    }

    #[test]
    fn a_bundle_for_another_runtime_environment_or_organization_is_refused() {
        let k = key();
        let signed = sign_bundle(&bundle(5), &k).unwrap();
        for other in [
            Expect {
                runtime: "rtm_2",
                ..expect(None)
            },
            Expect {
                environment: "env_2",
                ..expect(None)
            },
            Expect {
                organization: "org_2",
                ..expect(None)
            },
        ] {
            assert_eq!(
                verify_bundle(&signed, &k.verifying_key(), &other),
                Err(BundleError::WrongTarget)
            );
        }
    }

    #[test]
    fn an_older_bundle_is_refused_and_the_same_or_a_newer_one_is_taken() {
        let k = key();
        let old = sign_bundle(&bundle(4), &k).unwrap();
        assert_eq!(
            verify_bundle(&old, &k.verifying_key(), &expect(Some(5))),
            Err(BundleError::Stale { have: 5, got: 4 })
        );
        let same = sign_bundle(&bundle(5), &k).unwrap();
        assert!(verify_bundle(&same, &k.verifying_key(), &expect(Some(5))).is_ok());
        let newer = sign_bundle(&bundle(6), &k).unwrap();
        assert!(verify_bundle(&newer, &k.verifying_key(), &expect(Some(5))).is_ok());
    }

    #[test]
    fn a_signature_for_a_bundle_is_not_a_signature_for_a_request() {
        let k = key();
        let signed = sign_bundle(&bundle(5), &k).unwrap();
        // The bundle's text, signed for a bundle, offered as the signature of a request.
        let auth = RequestAuth {
            organization: "org_1".into(),
            runtime: "rtm_1".into(),
            timestamp: 100,
            signature: URL_SAFE_NO_PAD.encode(STANDARD.decode(&signed.signature).unwrap()),
        };
        assert_eq!(
            verify_request(
                &auth,
                &k.verifying_key(),
                "GET",
                "/runtime/v1/bundle",
                b"",
                100
            ),
            Err(RequestError::BadSignature)
        );
    }

    fn signed_request(k: &SigningKey, body: &[u8]) -> RequestAuth {
        let header = sign_request(
            k,
            "POST",
            "/runtime/v1/readings",
            body,
            "org_1",
            "rtm_1",
            1000,
        );
        parse_authorization(&header).unwrap()
    }

    #[test]
    fn a_signed_request_verifies_only_for_its_method_path_body_and_sender() {
        let k = key();
        let v = k.verifying_key();
        let auth = signed_request(&k, b"{}");
        assert_eq!(
            verify_request(&auth, &v, "POST", "/runtime/v1/readings", b"{}", 1000),
            Ok(())
        );
        for (method, path, body) in [
            ("GET", "/runtime/v1/readings", &b"{}"[..]),
            ("POST", "/runtime/v1/heartbeat", b"{}"),
            ("POST", "/runtime/v1/readings", b"{ }"),
        ] {
            assert_eq!(
                verify_request(&auth, &v, method, path, body, 1000),
                Err(RequestError::BadSignature),
                "{method} {path}"
            );
        }
        for forged in [
            RequestAuth {
                runtime: "rtm_2".into(),
                ..auth.clone()
            },
            RequestAuth {
                organization: "org_2".into(),
                ..auth.clone()
            },
        ] {
            assert_eq!(
                verify_request(&forged, &v, "POST", "/runtime/v1/readings", b"{}", 1000),
                Err(RequestError::BadSignature)
            );
        }
        assert_eq!(
            verify_request(
                &auth,
                &key().verifying_key(),
                "POST",
                "/runtime/v1/readings",
                b"{}",
                1000
            ),
            Err(RequestError::BadSignature)
        );
    }

    #[test]
    fn a_request_outside_the_clock_window_is_refused() {
        let k = key();
        let auth = signed_request(&k, b"");
        let v = k.verifying_key();
        let path = "/runtime/v1/readings";
        assert_eq!(
            verify_request(&auth, &v, "POST", path, b"", 1000 + CLOCK_WINDOW),
            Ok(())
        );
        assert_eq!(
            verify_request(&auth, &v, "POST", path, b"", 1000 + CLOCK_WINDOW + 1),
            Err(RequestError::Clock)
        );
        assert_eq!(
            verify_request(&auth, &v, "POST", path, b"", 1000 - CLOCK_WINDOW - 1),
            Err(RequestError::Clock)
        );
    }

    #[test]
    fn an_authorization_header_that_is_not_ours_does_not_parse() {
        for header in [
            "",
            "Bearer abc",
            "AxtreliaRuntime",
            "AxtreliaRuntime org=o,id=r,ts=1",
            "AxtreliaRuntime org=o,id=r,ts=x,sig=s",
            "AxtreliaRuntime org=o,id=r,ts=1,sig=s,extra=1",
        ] {
            assert_eq!(
                parse_authorization(header),
                Err(RequestError::Malformed),
                "{header}"
            );
        }
    }

    #[test]
    fn an_enrolment_token_round_trips_and_rejects_other_shapes() {
        let token = EnrolmentToken {
            organization: "org_1".into(),
            runtime: "rtm_1".into(),
            secret: random_secret().unwrap(),
        };
        assert_eq!(EnrolmentToken::parse(&token.render()), Some(token.clone()));
        assert_eq!(
            EnrolmentToken::parse(&format!("  {}\n", token.render())),
            Some(token)
        );
        for bad in ["", "axe1.a.b", "axe2.a.b.c", "axe1.a.b.c.d", "axe1.a.b."] {
            assert_eq!(EnrolmentToken::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn secrets_are_random_and_hash_to_something_else() {
        let (a, b) = (random_secret().unwrap(), random_secret().unwrap());
        assert_ne!(a, b);
        assert!(a.len() >= 40);
        assert_ne!(hash_secret(&a), hash_secret(&b));
        assert_eq!(hash_secret(&a).len(), 32);
        assert!(
            !hash_secret(&a)
                .windows(a.len().min(8))
                .any(|w| w == a.as_bytes()[..a.len().min(8)].to_vec().as_slice())
        );
    }

    #[test]
    fn keys_survive_being_written_down() {
        let k = key();
        let again = decode_signing_key(&encode_key(&k.to_bytes())).unwrap();
        assert_eq!(again.to_bytes(), k.to_bytes());
        let public = decode_verifying_key(&encode_key(k.verifying_key().as_bytes())).unwrap();
        assert_eq!(public, k.verifying_key());
        assert_eq!(decode_signing_key("short"), Err(KeyError::Malformed));
        assert_eq!(
            decode_verifying_key(&encode_key(&[1u8; 5])),
            Err(KeyError::Malformed)
        );
    }
}
