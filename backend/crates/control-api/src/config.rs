//! The only place that reads environment variables. Problems are collected and name the
//! variable, never its value, so a bad secret does not end up in logs.

use std::net::SocketAddr;

#[derive(Debug, Clone)]
pub struct ServeConfig {
    pub database_url: String,
    pub bind_addr: SocketAddr,
    /// Expected `iss` of access tokens.
    pub auth_issuer: String,
    /// Expected `aud` of access tokens.
    pub auth_audience: String,
    /// Path of a JWKS document holding the identity provider's public signing keys.
    pub auth_jwks_file: String,
    /// Path of the master keys that encrypt stored credentials.
    pub secret_key_file: String,
    /// Path of the key that signs bundles for edge runtimes. Optional: without it runtimes
    /// can be made but not given a bundle.
    pub signing_key_file: Option<String>,
    /// Whether connectors may reach private networks. Off unless switched on.
    pub allow_private_egress: bool,
    /// A Bot API server at a private address, for a self-hosted one or a test. Only with
    /// private egress, and only an address: it can never name a public host.
    pub telegram_api_addr: Option<SocketAddr>,
}

#[derive(Debug, Clone)]
pub struct MigrateConfig {
    pub migration_database_url: String,
}

const DEFAULT_BIND: &str = "127.0.0.1:20080";

/// Loopback, a private range or a link-local address: somewhere only the operator's own
/// network reaches.
fn is_private(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            // fc00::/7 is unique local, fe80::/10 is link-local.
            v6.is_loopback()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

impl ServeConfig {
    pub fn from_env() -> Result<Self, Vec<String>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let database_url = non_empty(&get, "DATABASE_URL", &mut problems);
        let auth_issuer = non_empty(&get, "AUTH_ISSUER", &mut problems);
        let auth_audience = non_empty(&get, "AUTH_AUDIENCE", &mut problems);
        let auth_jwks_file = non_empty(&get, "AUTH_JWKS_FILE", &mut problems);
        let secret_key_file = non_empty(&get, "SECRET_KEY_FILE", &mut problems);
        let signing_key_file = get("SIGNING_KEY_FILE").filter(|v| !v.is_empty());
        let allow_private_egress = match get("ALLOW_PRIVATE_EGRESS").as_deref() {
            None | Some("" | "false") => false,
            Some("true") => true,
            Some(_) => {
                problems.push("ALLOW_PRIVATE_EGRESS must be true or false".to_string());
                false
            }
        };
        let telegram_api_addr = match get("TELEGRAM_API_ADDR").as_deref() {
            None | Some("") => None,
            Some(value) => match value.parse::<SocketAddr>() {
                Ok(address) if !is_private(address.ip()) => {
                    problems.push(
                        "TELEGRAM_API_ADDR must be a private or loopback address".to_string(),
                    );
                    None
                }
                Ok(address) if allow_private_egress => Some(address),
                Ok(_) => {
                    problems.push("TELEGRAM_API_ADDR needs ALLOW_PRIVATE_EGRESS=true".to_string());
                    None
                }
                Err(_) => {
                    problems.push("TELEGRAM_API_ADDR is not a valid socket address".to_string());
                    None
                }
            },
        };
        let bind = get("BIND_ADDR").unwrap_or_else(|| DEFAULT_BIND.to_string());
        let bind_addr = match bind.parse::<SocketAddr>() {
            Ok(a) => Some(a),
            Err(_) => {
                problems.push("BIND_ADDR is not a valid socket address".to_string());
                None
            }
        };
        match (
            database_url,
            bind_addr,
            auth_issuer,
            auth_audience,
            auth_jwks_file,
            secret_key_file,
        ) {
            (
                Some(database_url),
                Some(bind_addr),
                Some(auth_issuer),
                Some(auth_audience),
                Some(auth_jwks_file),
                Some(secret_key_file),
            ) if problems.is_empty() => Ok(Self {
                database_url,
                bind_addr,
                auth_issuer,
                auth_audience,
                auth_jwks_file,
                secret_key_file,
                signing_key_file,
                allow_private_egress,
                telegram_api_addr,
            }),
            _ => Err(problems),
        }
    }
}

impl MigrateConfig {
    pub fn from_env() -> Result<Self, Vec<String>> {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let url = non_empty(&get, "MIGRATION_DATABASE_URL", &mut problems);
        match url {
            Some(migration_database_url) => Ok(Self {
                migration_database_url,
            }),
            None => Err(problems),
        }
    }
}

fn non_empty(
    get: &impl Fn(&str) -> Option<String>,
    key: &str,
    problems: &mut Vec<String>,
) -> Option<String> {
    match get(key) {
        Some(v) if !v.trim().is_empty() => Some(v),
        _ => {
            problems.push(format!("{key} is required"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    const REQUIRED: [(&str, &str); 5] = [
        ("DATABASE_URL", "postgres://x"),
        ("AUTH_ISSUER", "https://idp.example.test"),
        ("AUTH_AUDIENCE", "axtrelia-api"),
        ("AUTH_JWKS_FILE", "/etc/axtrelia/jwks.json"),
        ("SECRET_KEY_FILE", "/etc/axtrelia/secrets.key"),
    ];

    #[test]
    fn serve_config_uses_default_bind_address() {
        let cfg = ServeConfig::from_lookup(lookup(&REQUIRED)).unwrap();
        assert_eq!(cfg.bind_addr.to_string(), DEFAULT_BIND);
        assert_eq!(cfg.auth_audience, "axtrelia-api");
    }

    #[test]
    fn every_missing_required_variable_is_reported_by_name() {
        let err = ServeConfig::from_lookup(lookup(&[])).unwrap_err();
        assert_eq!(
            err,
            vec![
                "DATABASE_URL is required".to_string(),
                "AUTH_ISSUER is required".to_string(),
                "AUTH_AUDIENCE is required".to_string(),
                "AUTH_JWKS_FILE is required".to_string(),
                "SECRET_KEY_FILE is required".to_string(),
            ]
        );
    }

    #[test]
    fn every_problem_is_collected_and_values_are_never_echoed() {
        let err = ServeConfig::from_lookup(lookup(&[
            ("DATABASE_URL", ""),
            ("BIND_ADDR", "not-an-address-s3cret"),
            ("AUTH_ISSUER", "i"),
            ("AUTH_AUDIENCE", "a"),
            ("AUTH_JWKS_FILE", "f"),
            ("SECRET_KEY_FILE", "k"),
        ]))
        .unwrap_err();
        assert_eq!(err.len(), 2);
        assert!(err.iter().all(|m| !m.contains("s3cret")));
    }

    #[test]
    fn private_egress_is_off_unless_said_so_exactly() {
        let with = |value: &'static str| {
            let mut pairs = REQUIRED.to_vec();
            pairs.push(("ALLOW_PRIVATE_EGRESS", value));
            ServeConfig::from_lookup(lookup(&pairs)).map(|c| c.allow_private_egress)
        };
        let unset = ServeConfig::from_lookup(lookup(&REQUIRED)).map(|c| c.allow_private_egress);
        assert_eq!(unset, Ok(false));
        assert_eq!(with("false"), Ok(false));
        assert_eq!(with("true"), Ok(true));
        assert!(with("yes").is_err());
    }

    #[test]
    fn a_telegram_server_is_an_address_and_needs_private_egress() {
        let with = |addr: &'static str, egress: &'static str| {
            let mut pairs = REQUIRED.to_vec();
            pairs.push(("TELEGRAM_API_ADDR", addr));
            pairs.push(("ALLOW_PRIVATE_EGRESS", egress));
            ServeConfig::from_lookup(lookup(&pairs)).map(|c| c.telegram_api_addr)
        };
        assert_eq!(
            with("127.0.0.1:20090", "true"),
            Ok(Some("127.0.0.1:20090".parse().unwrap()))
        );
        assert!(with("127.0.0.1:20090", "false").is_err());
        assert!(with("api.telegram.org:443", "true").is_err());
        // Never a public address, which would send the bot token across the internet in plain text.
        assert!(with("149.154.167.220:80", "true").is_err());
        assert!(with("[2001:4860:4860::8888]:80", "true").is_err());
        assert!(with("10.1.2.3:8081", "true").is_ok());
        assert!(with("[::1]:8081", "true").is_ok());
        let unset = ServeConfig::from_lookup(lookup(&REQUIRED)).map(|c| c.telegram_api_addr);
        assert_eq!(unset, Ok(None));
    }

    #[test]
    fn migrate_config_requires_its_own_url() {
        assert!(MigrateConfig::from_lookup(lookup(&[("DATABASE_URL", "postgres://app")])).is_err());
        let cfg =
            MigrateConfig::from_lookup(lookup(&[("MIGRATION_DATABASE_URL", "postgres://owner")]))
                .unwrap();
        assert_eq!(cfg.migration_database_url, "postgres://owner");
    }
}
