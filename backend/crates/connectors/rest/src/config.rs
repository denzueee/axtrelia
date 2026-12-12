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

/// Whether a path below the base URL means the same to every server that reads it. Some
/// servers and proxies decode separators or treat `..;` as `..`, so those are refused along
/// with queries and dot segments.
pub(crate) fn path_is_safe(path: &str) -> bool {
    // The URL parser removes some of these, so what it sends would differ from what was
    // checked. A space that is meant goes in as `%20`.
    if path.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if !lower.starts_with('/')
        || lower.contains(['?', '#', '\\'])
        || lower.contains("%2f")
        || lower.contains("%5c")
    {
        return false;
    }
    lower.split('/').all(|segment| {
        let segment = segment.replace("%2e", ".").replace("%3b", ";");
        segment != "." && segment != ".." && !segment.starts_with("..;")
    })
}

/// `http(s)://host/base` with nothing that a request would have to merge or drop.
fn base_url(text: &str, allowed: &[std::net::IpAddr]) -> Result<Url, &'static str> {
    // Private reach: whether a private address is allowed is decided when connecting. This
    // refuses what is never allowed.
    let guard = Guard::new(Reach::Private).allowing(allowed.iter().copied());
    let guard =
        GuardedClient::new(guard, std::time::Duration::from_secs(1)).map_err(|_| "unusable")?;
    // The URL parser drops these silently, so the stored text would not be what is dialled.
    if text.chars().any(|c| c.is_control() || c == ' ') {
        return Err("not_an_http_url");
    }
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
    if let Err(problem) = base_url(url, allowed) {
        issue("config/base_url", problem);
    }
    if config["health_path"]
        .as_str()
        .is_some_and(|path| !path_is_safe(path))
    {
        issue("config/health_path", "not_allowed");
    }

    let auth_type = config["auth_type"].as_str().unwrap_or("none");
    let wanted: &[&str] = match auth_type {
        "bearer" => &["token"],
        "basic" => &["username", "password"],
        "api_key" => &["api_key"],
        _ => &[],
    };
    for name in wanted {
        let field = format!("auth/{name}");
        let Some(value) = secrets.get(name).map(|s| s.expose()) else {
            issue(&field, "required");
            continue;
        };
        // Basic credentials are encoded before they reach the header; the others are sent raw.
        if auth_type != "basic" {
            if !is_header_value(value) {
                issue(&field, "not_allowed_in_a_header");
            }
        } else if value.chars().any(char::is_control) {
            issue(&field, "has_control_characters");
        } else if *name == "username" && value.contains(':') {
            issue(&field, "must_not_contain_a_colon");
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
