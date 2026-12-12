//! Rules about a connection's settings that the schemas cannot express.

use connector_sdk::{ConfigError, FieldIssue, Secrets};
use net_guard::{Guard, GuardedClient, Reach};
use serde_json::Value;
use url::Url;

/// Header names a user may not set: they belong to the client or to authentication.
const RESERVED_HEADERS: &[&str] = &[
    "authorization",
    "connection",
    "content-length",
    "content-type",
    "cookie",
    "host",
    "idempotency-key",
    "proxy-authorization",
    "transfer-encoding",
];

/// Words that suggest a header carries a credential, which settings must not hold.
const SECRET_WORDS: &[&str] = &["auth", "cookie", "key", "password", "secret", "token"];

fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn is_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
}

/// `http(s)://host/base` with nothing that a request would have to merge or drop.
fn base_url(text: &str) -> Result<Url, &'static str> {
    // Private reach: whether a private address is allowed is decided when connecting. This
    // refuses what is never allowed.
    let guard = GuardedClient::new(
        Guard::new(Reach::Private),
        std::time::Duration::from_secs(1),
    )
    .map_err(|_| "unusable")?;
    let url = guard.check_url(text).map_err(|error| match error {
        net_guard::EgressError::Blocked => "address_not_allowed",
        _ => "not_an_http_url",
    })?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err("must_not_have_query_or_fragment");
    }
    Ok(url)
}

/// Assumes the schemas passed.
pub(crate) fn check(
    config: &Value,
    secrets: &Secrets,
    allowed: &[std::net::IpAddr],
) -> Result<(), ConfigError> {
    let mut issues = Vec::new();
    let mut issue = |field: &str, issue: &str| {
        issues.push(FieldIssue {
            field: field.to_string(),
            issue: issue.to_string(),
        });
    };

    let url = config["base_url"].as_str().unwrap_or_default();
    // An operator may have opened an address that is closed otherwise.
    let opened = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .and_then(|h| h.trim_matches(['[', ']']).parse().ok())
        .is_some_and(|ip| allowed.contains(&ip));
    if !opened && let Err(problem) = base_url(url) {
        issue("config/base_url", problem);
    }

    let auth_type = config["auth_type"].as_str().unwrap_or("none");
    let wanted: &[&str] = match auth_type {
        "bearer" => &["token"],
        "basic" => &["username", "password"],
        "api_key" => &["api_key"],
        _ => &[],
    };
    for name in wanted {
        match secrets.get(name) {
            None => issue(&format!("auth/{name}"), "required"),
            Some(value) if !is_header_value(value.expose()) => {
                issue(&format!("auth/{name}"), "not_allowed_in_a_header");
            }
            Some(_) => {}
        }
    }
    for (name, _) in secrets.iter() {
        if !wanted.contains(&name) {
            issue(&format!("auth/{name}"), "not_used_by_this_authentication");
        }
    }

    let key_header = config["api_key_header"].as_str();
    match (auth_type, key_header) {
        ("api_key", None) => issue("config/api_key_header", "required"),
        ("api_key", Some(name)) => {
            let lower = name.to_ascii_lowercase();
            // `authorization` is a fine place for a key; the rest of the list is not.
            let reserved = RESERVED_HEADERS.contains(&lower.as_str()) && lower != "authorization";
            if !is_header_name(name) || reserved {
                issue("config/api_key_header", "not_allowed");
            }
        }
        (_, Some(_)) => issue("config/api_key_header", "not_used_by_this_authentication"),
        (_, None) => {}
    }

    if let Some(headers) = config["headers"].as_object() {
        for (name, value) in headers {
            let lower = name.to_ascii_lowercase();
            let field = format!(
                "config/headers/{}",
                name.chars().take(64).collect::<String>()
            );
            if !is_header_name(name)
                || RESERVED_HEADERS.contains(&lower.as_str())
                || key_header.is_some_and(|k| k.eq_ignore_ascii_case(name))
            {
                issue(&field, "not_allowed");
            } else if SECRET_WORDS.iter().any(|word| lower.contains(word)) {
                issue(&field, "looks_like_a_credential");
            } else if !value.as_str().is_some_and(is_header_value) {
                issue(&field, "not_allowed_in_a_header");
            }
        }
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(ConfigError(issues))
    }
}
