//! Rules about a connection's settings that the schema cannot express.

use std::net::IpAddr;

use connector_sdk::{ConfigError, FieldIssue, Secrets};
use net_guard::{Guard, Reach};
use serde_json::Value;

/// A host is an IP address or a plain name. Anything else would be resolved differently from
/// what was checked here.
fn is_host(text: &str) -> bool {
    text.parse::<IpAddr>().is_ok()
        || (!text.is_empty()
            && !text.starts_with(['.', '-'])
            && !text.ends_with(['.', '-'])
            && !text.contains("..")
            && text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)))
}

/// Assumes the schema passed.
pub(crate) fn check(
    config: &Value,
    secrets: &Secrets,
    allowed: &[IpAddr],
) -> Result<(), ConfigError> {
    let mut issues = Vec::new();
    let mut issue = |field: &str, issue: &str| {
        issues.push(FieldIssue {
            field: field.to_string(),
            issue: issue.to_string(),
        });
    };

    let host = config["host"].as_str().unwrap_or_default();
    if !is_host(host) {
        issue("config/host", "not_a_host_name_or_address");
    } else if let Ok(ip) = host.parse::<IpAddr>() {
        // Whether private networks are open at all is decided when connecting. This refuses
        // what is never dialled: public addresses, loopback and cloud metadata addresses.
        if !Guard::new(Reach::PrivateOnly)
            .allowing(allowed.iter().copied())
            .permits(ip)
        {
            issue("config/host", "address_not_allowed");
        }
    }
    // Modbus has no sign-in. A credential here would be stored and never used.
    for (name, _) in secrets.iter() {
        issue(&format!("auth/{name}"), "not_used_by_this_connector");
    }

    if issues.is_empty() {
        Ok(())
    } else {
        Err(ConfigError(issues))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_hosts_are_accepted() {
        for host in [
            "plc-1",
            "plc.plant.example",
            "10.0.0.5",
            "fd00::5",
            "a_b.c-d",
        ] {
            assert!(is_host(host), "{host}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for host in [
            "",
            " ",
            "a b",
            "a/b",
            "a@b",
            "[::1]",
            "a..b",
            ".a",
            "a-",
            "-a",
            "a:502",
            "fe80::1%1",
            "http://a",
            "a\n",
        ] {
            assert!(!is_host(host), "{host:?}");
        }
    }
}
