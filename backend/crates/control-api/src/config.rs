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
}

#[derive(Debug, Clone)]
pub struct MigrateConfig {
    pub migration_database_url: String,
}

const DEFAULT_BIND: &str = "127.0.0.1:20080";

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
        ) {
            (
                Some(database_url),
                Some(bind_addr),
                Some(auth_issuer),
                Some(auth_audience),
                Some(auth_jwks_file),
            ) if problems.is_empty() => Ok(Self {
                database_url,
                bind_addr,
                auth_issuer,
                auth_audience,
                auth_jwks_file,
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

    const REQUIRED: [(&str, &str); 4] = [
        ("DATABASE_URL", "postgres://x"),
        ("AUTH_ISSUER", "https://idp.example.test"),
        ("AUTH_AUDIENCE", "axtrelia-api"),
        ("AUTH_JWKS_FILE", "/etc/axtrelia/jwks.json"),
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
        ]))
        .unwrap_err();
        assert_eq!(err.len(), 2);
        assert!(err.iter().all(|m| !m.contains("s3cret")));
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
