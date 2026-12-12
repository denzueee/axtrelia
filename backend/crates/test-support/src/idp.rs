#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A throwaway identity provider for tests: a fresh Ed25519 key per instance, a JWKS document
//! to configure the authenticator and a way to mint tokens. No key material is stored in the
//! repository.

use std::sync::Arc;

use auth::JwtAuthenticator;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::SigningKey;
use ed25519_dalek::pkcs8::EncodePrivateKey;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rand::RngCore;
use rand::rngs::OsRng;
use serde_json::json;

pub const ISSUER: &str = "https://idp.example.test/realms/axtrelia";
pub const AUDIENCE: &str = "axtrelia-api";
const KID: &str = "test-key-1";

pub struct TestIdp {
    signing: SigningKey,
}

impl Default for TestIdp {
    fn default() -> Self {
        Self::new()
    }
}

impl TestIdp {
    pub fn new() -> Self {
        let mut seed = [0u8; 32];
        OsRng.fill_bytes(&mut seed);
        Self {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    pub fn jwks(&self) -> String {
        json!({"keys": [{
            "kty": "OKP", "crv": "Ed25519", "kid": KID, "use": "sig",
            "x": URL_SAFE_NO_PAD.encode(self.signing.verifying_key().to_bytes()),
        }]})
        .to_string()
    }

    pub fn authenticator(&self) -> Arc<JwtAuthenticator> {
        Arc::new(JwtAuthenticator::from_jwks(ISSUER, AUDIENCE, &self.jwks()).expect("jwks"))
    }

    /// A valid token for `subject` that expires in five minutes.
    pub fn token(&self, subject: &str, name: &str) -> String {
        self.token_with(json!({
            "sub": subject,
            "name": name,
            "iss": ISSUER,
            "aud": AUDIENCE,
            "exp": jsonwebtoken::get_current_timestamp() + 300,
        }))
    }

    pub fn token_with(&self, claims: serde_json::Value) -> String {
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some(KID.to_string());
        let der = self.signing.to_pkcs8_der().unwrap();
        jsonwebtoken::encode(&header, &claims, &EncodingKey::from_ed_der(der.as_bytes())).unwrap()
    }
}
