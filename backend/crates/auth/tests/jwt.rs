#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Token verification against keys generated for each test run. No key material is stored in
//! the repository.

use auth::{AuthError, Authenticator, ConfigError, Identity, JwtAuthenticator};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use ed25519_dalek::pkcs8::EncodePrivateKey;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header};
use rand::RngCore;
use rand::rngs::OsRng;
use serde_json::{Value, json};

const ISSUER: &str = "https://idp.example.test/realms/axtrelia";
const AUDIENCE: &str = "axtrelia-api";

struct Keys {
    signing: SigningKey,
}

impl Keys {
    fn generate() -> Self {
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    fn public_bytes(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    fn encoding(&self) -> EncodingKey {
        let der = self.signing.to_pkcs8_der().unwrap();
        EncodingKey::from_ed_der(der.as_bytes())
    }

    fn sign(&self, kid: Option<&str>, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = kid.map(str::to_owned);
        jsonwebtoken::encode(&header, claims, &self.encoding()).unwrap()
    }

    fn jwks(&self, kid: &str) -> String {
        json!({"keys": [{
            "kty": "OKP", "crv": "Ed25519", "kid": kid, "use": "sig",
            "x": URL_SAFE_NO_PAD.encode(self.public_bytes()),
        }]})
        .to_string()
    }
}

fn now() -> u64 {
    jsonwebtoken::get_current_timestamp()
}

fn claims() -> Value {
    json!({
        "sub": "user-1", "iss": ISSUER, "aud": AUDIENCE,
        "exp": now() + 300, "name": "Ada Lovelace",
    })
}

fn with(claims: Value, key: &str, value: Value) -> Value {
    let mut claims = claims;
    claims[key] = value;
    claims
}

fn without(claims: Value, key: &str) -> Value {
    let mut claims = claims;
    claims.as_object_mut().unwrap().remove(key);
    claims
}

fn authenticator(keys: &Keys) -> JwtAuthenticator {
    JwtAuthenticator::new(ISSUER, AUDIENCE)
        .with_key(
            "k1",
            Algorithm::EdDSA,
            DecodingKey::from_ed_der(&keys.public_bytes()),
        )
        .unwrap()
}

#[test]
fn a_valid_token_yields_the_verified_identity() {
    let keys = Keys::generate();
    let identity = authenticator(&keys)
        .verify(&keys.sign(Some("k1"), &claims()))
        .unwrap();
    assert_eq!(
        identity,
        Identity {
            subject: "user-1".into(),
            display_name: Some("Ada Lovelace".into())
        }
    );
}

#[test]
fn keys_loaded_from_a_jwks_document_verify_tokens() {
    let keys = Keys::generate();
    let auth = JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &keys.jwks("kid-a")).unwrap();
    assert_eq!(auth.key_count(), 1);
    assert!(auth.verify(&keys.sign(Some("kid-a"), &claims())).is_ok());
}

#[test]
fn a_jwks_key_without_an_id_is_not_used() {
    let keys = Keys::generate();
    let jwks = json!({"keys": [{
        "kty": "OKP", "crv": "Ed25519",
        "x": URL_SAFE_NO_PAD.encode(keys.public_bytes()),
    }]})
    .to_string();
    assert_eq!(
        JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &jwks).unwrap_err(),
        ConfigError::NoUsableKeys
    );
}

#[test]
fn encryption_keys_and_other_algorithms_are_not_loaded() {
    let keys = Keys::generate();
    let x = URL_SAFE_NO_PAD.encode(keys.public_bytes());
    for extra in [
        json!({"use": "enc"}),
        json!({"alg": "RSA-OAEP"}),
        json!({"alg": "RS256"}),
    ] {
        let mut jwk = json!({"kty": "OKP", "crv": "Ed25519", "kid": "k1", "x": x});
        for (name, value) in extra.as_object().unwrap() {
            jwk[name] = value.clone();
        }
        let jwks = json!({"keys": [jwk]}).to_string();
        assert_eq!(
            JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &jwks).unwrap_err(),
            ConfigError::NoUsableKeys,
            "loaded a key with {extra}"
        );
    }
}

#[test]
fn an_encryption_key_sharing_an_id_does_not_replace_the_signing_key() {
    let signing = Keys::generate();
    let other = Keys::generate();
    let jwks = json!({"keys": [
        {"kty": "OKP", "crv": "Ed25519", "kid": "k1", "use": "sig",
         "x": URL_SAFE_NO_PAD.encode(signing.public_bytes())},
        {"kty": "OKP", "crv": "Ed25519", "kid": "k1", "use": "enc",
         "x": URL_SAFE_NO_PAD.encode(other.public_bytes())},
    ]})
    .to_string();
    let auth = JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &jwks).unwrap();
    assert!(auth.verify(&signing.sign(Some("k1"), &claims())).is_ok());
    assert!(auth.verify(&other.sign(Some("k1"), &claims())).is_err());
}

#[test]
fn two_signing_keys_with_one_id_are_a_configuration_error() {
    let key = |k: &Keys| {
        json!({"kty": "OKP", "crv": "Ed25519", "kid": "k1",
               "x": URL_SAFE_NO_PAD.encode(k.public_bytes())})
    };
    let jwks = json!({"keys": [key(&Keys::generate()), key(&Keys::generate())]}).to_string();
    assert_eq!(
        JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &jwks).unwrap_err(),
        ConfigError::DuplicateKeyId
    );
}

#[test]
fn expired_tokens_are_refused_beyond_the_small_leeway() {
    let keys = Keys::generate();
    let auth = authenticator(&keys);
    let long_gone = with(claims(), "exp", json!(now() - 3600));
    assert_eq!(
        auth.verify(&keys.sign(Some("k1"), &long_gone)),
        Err(AuthError::Invalid)
    );
}

#[test]
fn tokens_not_yet_valid_are_refused() {
    let keys = Keys::generate();
    let auth = authenticator(&keys);
    let early = with(claims(), "nbf", json!(now() + 3600));
    assert_eq!(
        auth.verify(&keys.sign(Some("k1"), &early)),
        Err(AuthError::Invalid)
    );
}

#[test]
fn wrong_issuer_audience_or_missing_claims_are_refused() {
    let keys = Keys::generate();
    let auth = authenticator(&keys);
    let bad = [
        with(claims(), "iss", json!("https://evil.example.test")),
        with(claims(), "aud", json!("another-api")),
        without(claims(), "iss"),
        without(claims(), "aud"),
        without(claims(), "exp"),
        without(claims(), "sub"),
        with(claims(), "sub", json!("")),
    ];
    for claims in bad {
        assert_eq!(
            auth.verify(&keys.sign(Some("k1"), &claims)),
            Err(AuthError::Invalid),
            "accepted {claims}"
        );
    }
}

#[test]
fn a_token_for_a_list_of_audiences_is_accepted_when_it_includes_ours() {
    let keys = Keys::generate();
    let both = with(claims(), "aud", json!(["other", AUDIENCE]));
    assert!(
        authenticator(&keys)
            .verify(&keys.sign(Some("k1"), &both))
            .is_ok()
    );
}

#[test]
fn unknown_or_missing_key_ids_are_refused() {
    let keys = Keys::generate();
    let auth = authenticator(&keys);
    assert_eq!(
        auth.verify(&keys.sign(Some("other"), &claims())),
        Err(AuthError::Invalid)
    );
    assert_eq!(
        auth.verify(&keys.sign(None, &claims())),
        Err(AuthError::Invalid)
    );
}

#[test]
fn a_token_signed_by_another_key_is_refused_even_with_a_known_key_id() {
    let trusted = Keys::generate();
    let attacker = Keys::generate();
    assert_eq!(
        authenticator(&trusted).verify(&attacker.sign(Some("k1"), &claims())),
        Err(AuthError::Invalid)
    );
}

#[test]
fn a_tampered_payload_is_refused() {
    let keys = Keys::generate();
    let token = keys.sign(Some("k1"), &claims());
    let mut parts: Vec<String> = token.split('.').map(str::to_owned).collect();
    let forged = with(claims(), "sub", json!("admin"));
    parts[1] = URL_SAFE_NO_PAD.encode(forged.to_string());
    assert_eq!(
        authenticator(&keys).verify(&parts.join(".")),
        Err(AuthError::Invalid)
    );
}

#[test]
fn the_none_algorithm_is_refused() {
    let keys = Keys::generate();
    let header =
        URL_SAFE_NO_PAD.encode(json!({"alg": "none", "typ": "JWT", "kid": "k1"}).to_string());
    let body = URL_SAFE_NO_PAD.encode(claims().to_string());
    for token in [format!("{header}.{body}."), format!("{header}.{body}")] {
        assert_eq!(authenticator(&keys).verify(&token), Err(AuthError::Invalid));
    }
}

#[test]
fn an_hmac_token_keyed_with_the_public_key_is_refused() {
    // The classic algorithm confusion attack: sign with HS256 using the public key as secret.
    let keys = Keys::generate();
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("k1".into());
    let forged = jsonwebtoken::encode(
        &header,
        &claims(),
        &EncodingKey::from_secret(&keys.public_bytes()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        authenticator(&keys).verify(&forged),
        Err(AuthError::Invalid)
    );
}

#[test]
fn malformed_input_is_refused_without_panicking() {
    let keys = Keys::generate();
    let auth = authenticator(&keys);
    for token in [
        "",
        "abc",
        "a.b",
        "a.b.c",
        "....",
        "\u{0}",
        &"x".repeat(100_000),
    ] {
        assert_eq!(auth.verify(token), Err(AuthError::Invalid));
    }
}

#[test]
fn refusals_never_reveal_the_reason() {
    assert_eq!(AuthError::Invalid.to_string(), "invalid credentials");
    assert_eq!(AuthError::Missing.to_string(), "authentication required");
}
