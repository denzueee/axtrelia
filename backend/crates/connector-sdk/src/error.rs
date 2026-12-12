use std::fmt;

use serde::Serialize;

/// The shared error taxonomy. Every failure a connector reports is one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorClass {
    Network,
    Dns,
    Tls,
    Authentication,
    Authorization,
    Protocol,
    Schema,
    Timeout,
    UnsupportedOperation,
    RateLimited,
    Internal,
}

impl ErrorClass {
    /// Whether trying the same request again could succeed, unless the adapter knows better.
    fn retryable_by_default(self) -> bool {
        matches!(
            self,
            Self::Network | Self::Dns | Self::Timeout | Self::RateLimited
        )
    }
}

/// A connector failure that is safe to store and to show.
///
/// The message is a `&'static str` on purpose: it cannot carry a secret, a URL or a piece of
/// the remote system's response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
pub struct ConnectorError {
    pub class: ErrorClass,
    pub message: &'static str,
    pub retryable: bool,
    /// The status code of the remote system, where its protocol has one.
    pub status: Option<u16>,
}

impl ConnectorError {
    pub fn new(class: ErrorClass, message: &'static str) -> Self {
        Self {
            class,
            message,
            retryable: class.retryable_by_default(),
            status: None,
        }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    pub fn retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }
}

impl fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.class, self.message)
    }
}

/// One thing wrong with a connection's settings. It names the field and the rule, never the
/// value that was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FieldIssue {
    /// JSON pointer into the settings, prefixed with `config` or `auth`.
    pub field: String,
    pub issue: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the settings are not valid")]
pub struct ConfigError(pub Vec<FieldIssue>);

impl ConfigError {
    pub fn single(field: impl Into<String>, issue: impl Into<String>) -> Self {
        Self(vec![FieldIssue {
            field: field.into(),
            issue: issue.into(),
        }])
    }
}
