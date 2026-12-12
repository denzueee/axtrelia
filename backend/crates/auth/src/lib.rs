//! Verifies bearer tokens issued by an OpenID Connect provider and turns them into a verified
//! identity. The control plane trusts nothing from a request except what passes here.
//!
//! Rules enforced by [`JwtAuthenticator`]:
//! - only asymmetric algorithms (RS256, ES256, EdDSA); `none` and HMAC are never accepted;
//! - the algorithm is fixed by the type of the configured key, not by the token header, so a
//!   token cannot switch an RSA public key into an HMAC secret;
//! - the token must name a known key id (`kid`);
//! - issuer, audience, expiry and subject are all required.
//!
//! Failures never say why a token was refused, so a caller cannot probe the configuration.

use std::collections::HashMap;

use jsonwebtoken::jwk::{
    AlgorithmParameters, EllipticCurve, EllipticCurveKeyParameters, Jwk, JwkSet, KeyAlgorithm,
    PublicKeyUse,
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use serde::Deserialize;

const MAX_SUBJECT: usize = 255;
const MAX_DISPLAY_NAME: usize = 200;
const LEEWAY_SECONDS: u64 = 30;

/// Who the token says the caller is, after the signature and claims were verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub subject: String,
    /// `None` when the token carries no usable name, which is common for access tokens. The
    /// caller must then keep whatever name it already has.
    pub display_name: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    /// No credentials were sent.
    #[error("authentication required")]
    Missing,
    /// Anything wrong with the credentials. Deliberately one case.
    #[error("invalid credentials")]
    Invalid,
}

pub trait Authenticator: Send + Sync {
    fn verify(&self, token: &str) -> Result<Identity, AuthError>;
}

/// Extracts the token from an `Authorization` header value.
pub fn bearer_token(header_value: Option<&str>) -> Result<&str, AuthError> {
    let value = header_value.ok_or(AuthError::Missing)?;
    let (scheme, token) = value.split_once(' ').ok_or(AuthError::Invalid)?;
    if !scheme.eq_ignore_ascii_case("bearer") || token.trim().is_empty() || token.contains(' ') {
        return Err(AuthError::Invalid);
    }
    Ok(token)
}

#[derive(Debug, Deserialize)]
struct Claims {
    sub: String,
    name: Option<String>,
    preferred_username: Option<String>,
}

pub struct JwtAuthenticator {
    issuer: String,
    audience: String,
    keys: HashMap<String, (Algorithm, DecodingKey)>,
}

impl std::fmt::Debug for JwtAuthenticator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwtAuthenticator")
            .field("issuer", &self.issuer)
            .field("audience", &self.audience)
            .field("keys", &self.keys.len())
            .finish()
    }
}

impl JwtAuthenticator {
    pub fn new(issuer: impl Into<String>, audience: impl Into<String>) -> Self {
        Self {
            issuer: issuer.into(),
            audience: audience.into(),
            keys: HashMap::new(),
        }
    }

    /// Adds one signing key. Only asymmetric algorithms are accepted.
    pub fn with_key(
        mut self,
        kid: impl Into<String>,
        algorithm: Algorithm,
        key: DecodingKey,
    ) -> Result<Self, ConfigError> {
        if !is_allowed(algorithm) {
            return Err(ConfigError::UnsupportedAlgorithm);
        }
        self.keys.insert(kid.into(), (algorithm, key));
        Ok(self)
    }

    /// Loads the signing keys from a JWKS document. Keys that are not for signatures (`use`),
    /// whose declared `alg` is not the supported one for their type, without an id, symmetric
    /// or on an unsupported curve are skipped. At least one usable key is required, and two
    /// usable keys must not share an id.
    pub fn from_jwks(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        jwks_json: &str,
    ) -> Result<Self, ConfigError> {
        let set: JwkSet = serde_json::from_str(jwks_json).map_err(|_| ConfigError::BadJwks)?;
        let mut auth = Self::new(issuer, audience);
        for jwk in &set.keys {
            let Some(kid) = jwk.common.key_id.clone() else {
                continue;
            };
            let Some(algorithm) = algorithm_for(jwk) else {
                continue;
            };
            let Ok(key) = DecodingKey::from_jwk(jwk) else {
                continue;
            };
            if auth.keys.insert(kid, (algorithm, key)).is_some() {
                return Err(ConfigError::DuplicateKeyId);
            }
        }
        if auth.keys.is_empty() {
            return Err(ConfigError::NoUsableKeys);
        }
        Ok(auth)
    }

    pub fn key_count(&self) -> usize {
        self.keys.len()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("the JWKS document is not valid")]
    BadJwks,
    #[error("the JWKS document has no usable signing key")]
    NoUsableKeys,
    #[error("the JWKS document repeats a key id")]
    DuplicateKeyId,
    #[error("only RS256, ES256 and EdDSA are supported")]
    UnsupportedAlgorithm,
}

fn is_allowed(algorithm: Algorithm) -> bool {
    matches!(
        algorithm,
        Algorithm::RS256 | Algorithm::ES256 | Algorithm::EdDSA
    )
}

fn algorithm_for(jwk: &Jwk) -> Option<Algorithm> {
    // Providers publish encryption keys in the same document; they must never verify tokens.
    if matches!(&jwk.common.public_key_use, Some(u) if *u != PublicKeyUse::Signature) {
        return None;
    }
    let algorithm = algorithm_for_type(jwk)?;
    let declared_matches = match jwk.common.key_algorithm {
        None => true,
        Some(KeyAlgorithm::RS256) => algorithm == Algorithm::RS256,
        Some(KeyAlgorithm::ES256) => algorithm == Algorithm::ES256,
        Some(KeyAlgorithm::EdDSA) => algorithm == Algorithm::EdDSA,
        Some(_) => false,
    };
    declared_matches.then_some(algorithm)
}

fn algorithm_for_type(jwk: &Jwk) -> Option<Algorithm> {
    match &jwk.algorithm {
        AlgorithmParameters::RSA(_) => Some(Algorithm::RS256),
        AlgorithmParameters::EllipticCurve(EllipticCurveKeyParameters {
            curve: EllipticCurve::P256,
            ..
        }) => Some(Algorithm::ES256),
        AlgorithmParameters::OctetKeyPair(p) if p.curve == EllipticCurve::Ed25519 => {
            Some(Algorithm::EdDSA)
        }
        _ => None,
    }
}

impl Authenticator for JwtAuthenticator {
    fn verify(&self, token: &str) -> Result<Identity, AuthError> {
        let header = jsonwebtoken::decode_header(token).map_err(|_| AuthError::Invalid)?;
        let kid = header.kid.ok_or(AuthError::Invalid)?;
        let (algorithm, key) = self.keys.get(&kid).ok_or(AuthError::Invalid)?;
        // The header may only repeat what the key already fixes.
        if header.alg != *algorithm {
            return Err(AuthError::Invalid);
        }
        let mut validation = Validation::new(*algorithm);
        validation.leeway = LEEWAY_SECONDS;
        validation.validate_nbf = true;
        validation.set_issuer(&[&self.issuer]);
        validation.set_audience(&[&self.audience]);
        validation.set_required_spec_claims(&["exp", "sub", "iss", "aud"]);
        let claims = jsonwebtoken::decode::<Claims>(token, key, &validation)
            .map_err(|_| AuthError::Invalid)?
            .claims;
        identity_from(claims)
    }
}

/// Control characters are dropped: PostgreSQL rejects NUL in text, and none of them belong in
/// a name that is shown to other people.
fn clean_name(raw: &str) -> String {
    let visible: String = raw.chars().filter(|c| !c.is_control()).collect();
    visible.trim().chars().take(MAX_DISPLAY_NAME).collect()
}

fn identity_from(claims: Claims) -> Result<Identity, AuthError> {
    // A subject is an identifier, so it is refused rather than rewritten.
    if claims.sub.is_empty()
        || claims.sub.len() > MAX_SUBJECT
        || claims.sub.chars().any(char::is_control)
    {
        return Err(AuthError::Invalid);
    }
    let display_name = [claims.name, claims.preferred_username]
        .into_iter()
        .flatten()
        .map(|n| clean_name(&n))
        .find(|n| !n.is_empty());
    Ok(Identity {
        subject: claims.sub,
        display_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearer_header_parsing() {
        assert_eq!(bearer_token(None), Err(AuthError::Missing));
        assert_eq!(bearer_token(Some("Bearer abc.def.ghi")), Ok("abc.def.ghi"));
        assert_eq!(bearer_token(Some("bearer abc")), Ok("abc"));
        assert_eq!(bearer_token(Some("Basic abc")), Err(AuthError::Invalid));
        assert_eq!(bearer_token(Some("Bearer")), Err(AuthError::Invalid));
        assert_eq!(bearer_token(Some("Bearer ")), Err(AuthError::Invalid));
        assert_eq!(bearer_token(Some("Bearer a b")), Err(AuthError::Invalid));
    }

    #[test]
    fn display_name_falls_back_in_order_and_is_bounded() {
        let named = identity_from(Claims {
            sub: "s".into(),
            name: Some("  Ada  ".into()),
            preferred_username: Some("ada1".into()),
        })
        .unwrap();
        assert_eq!(named.display_name.as_deref(), Some("Ada"));

        let username = identity_from(Claims {
            sub: "s".into(),
            name: Some("   ".into()),
            preferred_username: Some("ada1".into()),
        })
        .unwrap();
        assert_eq!(username.display_name.as_deref(), Some("ada1"));

        let none = identity_from(Claims {
            sub: "s".into(),
            name: None,
            preferred_username: None,
        })
        .unwrap();
        assert_eq!(none.display_name, None);

        let long = identity_from(Claims {
            sub: "s".into(),
            name: Some("x".repeat(500)),
            preferred_username: None,
        })
        .unwrap();
        assert_eq!(long.display_name.unwrap().chars().count(), MAX_DISPLAY_NAME);

        let control = identity_from(Claims {
            sub: "s".into(),
            name: Some("Ada\u{0}\n".into()),
            preferred_username: None,
        })
        .unwrap();
        assert_eq!(control.display_name.as_deref(), Some("Ada"));
    }

    #[test]
    fn an_empty_or_oversized_subject_is_refused() {
        for sub in [
            String::new(),
            "x".repeat(MAX_SUBJECT + 1),
            "a\u{0}b".to_string(),
        ] {
            let result = identity_from(Claims {
                sub,
                name: None,
                preferred_username: None,
            });
            assert_eq!(result, Err(AuthError::Invalid));
        }
    }

    #[test]
    fn symmetric_algorithms_cannot_be_configured() {
        let result = JwtAuthenticator::new("i", "a").with_key(
            "k",
            Algorithm::HS256,
            DecodingKey::from_secret(b"shared").unwrap(),
        );
        assert_eq!(result.unwrap_err(), ConfigError::UnsupportedAlgorithm);
    }

    #[test]
    fn a_jwks_without_usable_keys_is_rejected() {
        assert_eq!(
            JwtAuthenticator::from_jwks("i", "a", "not json").unwrap_err(),
            ConfigError::BadJwks
        );
        assert_eq!(
            JwtAuthenticator::from_jwks("i", "a", r#"{"keys":[]}"#).unwrap_err(),
            ConfigError::NoUsableKeys
        );
        // A symmetric key must never be loaded as a verification key.
        let hmac = r#"{"keys":[{"kty":"oct","kid":"k","k":"c2VjcmV0"}]}"#;
        assert_eq!(
            JwtAuthenticator::from_jwks("i", "a", hmac).unwrap_err(),
            ConfigError::NoUsableKeys
        );
    }
}
