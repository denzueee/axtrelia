//! Types shared by every module: identifiers, tenant context and the error taxonomy.
//! No I/O and no framework types live here.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// The form shown in the API, for example `org_0190...` (32 hex digits).
            pub fn public(&self) -> String {
                format!(concat!($prefix, "_{}"), self.0.simple())
            }

            /// Reads the API form back. Another type's prefix is refused.
            pub fn from_public(value: &str) -> Option<Self> {
                let hex = value.strip_prefix(concat!($prefix, "_"))?;
                if hex.len() != 32 {
                    return None;
                }
                Uuid::try_parse(hex).ok().map(Self)
            }

            /// A new time-ordered (UUIDv7) identifier.
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl From<Uuid> for $name {
            fn from(value: Uuid) -> Self {
                Self(value)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

uuid_id!(
    /// Identifier of an organization, the tenant and isolation boundary.
    OrganizationId, "org"
);
uuid_id!(
    /// Identifier of a person or service identity known to the platform.
    UserId, "usr"
);
uuid_id!(
    /// Identifier of a user's membership in one organization.
    MembershipId, "mbr"
);
uuid_id!(WorkspaceId, "wsp");
uuid_id!(ProjectId, "prj");
uuid_id!(EnvironmentId, "env");
uuid_id!(RoleBindingId, "rb");
uuid_id!(ConnectionId, "conn");
uuid_id!(AssetId, "ast");
uuid_id!(DataPointId, "dpt");
uuid_id!(WorkflowId, "wfl");
uuid_id!(ExecutionId, "exe");
uuid_id!(EventId, "evt");
uuid_id!(DeliveryId, "dlv");
uuid_id!(VersionId, "ver");
uuid_id!(DeploymentId, "dep");
uuid_id!(RuntimeId, "rtm");
uuid_id!(AuditEventId, "aud");

/// Proof of which tenant a piece of work belongs to.
/// Built only from an authenticated credential or a runtime job, never from request input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TenantContext {
    organization_id: OrganizationId,
}

impl TenantContext {
    /// Call sites are limited to the auth layer and the runtime job loader.
    pub fn from_authenticated(organization_id: OrganizationId) -> Self {
        Self { organization_id }
    }

    pub fn organization_id(&self) -> OrganizationId {
        self.organization_id
    }
}

/// Time-ordered id with a readable type prefix, for example `req_01J...`.
pub fn prefixed_id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::now_v7().simple())
}

/// One entry of `error.details`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub field: Option<String>,
    pub issue: String,
}

/// Application errors. The mapping to HTTP lives in `status()` as a plain number so this
/// crate stays free of web types.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("validation failed")]
    Validation(Vec<ErrorDetail>),
    #[error("authentication required")]
    Unauthenticated,
    #[error("permission denied")]
    PermissionDenied,
    /// Also used when an object exists in another tenant, so existence is not revealed.
    #[error("resource not found")]
    NotFound,
    /// A change that needs a second person was approved by the person who asked for it.
    #[error("self approval is not allowed")]
    SelfApproval,
    #[error("conflict: {0}")]
    Conflict(String),
    /// Too many of this kind of request; try again later.
    #[error("rate limited")]
    RateLimited,
    #[error("payload too large")]
    PayloadTooLarge,
    #[error("unsupported media type")]
    UnsupportedMediaType,
    #[error("service unavailable: {0}")]
    Unavailable(String),
    #[error("internal error")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Validation(_) => "VALIDATION_FAILED",
            Self::Unauthenticated => "UNAUTHENTICATED",
            Self::PermissionDenied => "PERMISSION_DENIED",
            Self::NotFound => "NOT_FOUND",
            Self::SelfApproval => "SELF_APPROVAL_NOT_ALLOWED",
            Self::Conflict(_) => "CONFLICT",
            Self::RateLimited => "RATE_LIMITED",
            Self::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            Self::UnsupportedMediaType => "UNSUPPORTED_MEDIA_TYPE",
            Self::Unavailable(_) => "SERVICE_UNAVAILABLE",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::Validation(_) => 422,
            Self::Unauthenticated => 401,
            Self::PermissionDenied => 403,
            Self::NotFound => 404,
            Self::SelfApproval => 403,
            Self::Conflict(_) => 409,
            Self::RateLimited => 429,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedMediaType => 415,
            Self::Unavailable(_) => 503,
            Self::Internal(_) => 500,
        }
    }

    /// Text that is safe to show a client. Internal causes are never included.
    pub fn public_message(&self) -> String {
        match self {
            Self::Validation(_) => "The request is not valid.".into(),
            Self::Unauthenticated => "Authentication is required.".into(),
            Self::PermissionDenied => "You do not have permission to do this.".into(),
            Self::NotFound => "The resource was not found.".into(),
            Self::SelfApproval => "Someone else has to approve this.".into(),
            Self::Conflict(m) => m.clone(),
            Self::RateLimited => "Too many requests. Try again in a moment.".into(),
            Self::PayloadTooLarge => "The request body is too large.".into(),
            Self::UnsupportedMediaType => "Send the body as application/json.".into(),
            Self::Unavailable(_) => "The service is temporarily unavailable.".into(),
            Self::Internal(_) => "An internal error occurred.".into(),
        }
    }

    pub fn details(&self) -> Vec<ErrorDetail> {
        match self {
            Self::Validation(d) => d.clone(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn public_ids_round_trip_and_refuse_other_shapes() {
        let id = super::OrganizationId::new();
        let text = id.public();
        assert!(text.starts_with("org_"));
        assert_eq!(super::OrganizationId::from_public(&text), Some(id));
        for bad in [
            id.0.to_string(),
            super::WorkspaceId(id.0).public(),
            format!("org_{}", id.0),
            "org_".to_string(),
            "org_zz".to_string(),
        ] {
            assert_eq!(super::OrganizationId::from_public(&bad), None, "{bad}");
        }
    }

    use super::*;

    #[test]
    fn prefixed_ids_carry_prefix_and_are_unique() {
        let a = prefixed_id("req");
        let b = prefixed_id("req");
        assert!(a.starts_with("req_"));
        assert_ne!(a, b);
    }

    #[test]
    fn organization_ids_are_time_ordered() {
        let a = OrganizationId::new();
        let b = OrganizationId::new();
        assert!(a.0 <= b.0);
    }

    #[test]
    fn tenant_context_exposes_only_its_organization() {
        let org = OrganizationId::new();
        assert_eq!(
            TenantContext::from_authenticated(org).organization_id(),
            org
        );
    }

    #[test]
    fn every_error_has_a_stable_code_and_status() {
        let cases: Vec<(AppError, &str, u16)> = vec![
            (AppError::Validation(vec![]), "VALIDATION_FAILED", 422),
            (AppError::Unauthenticated, "UNAUTHENTICATED", 401),
            (AppError::PermissionDenied, "PERMISSION_DENIED", 403),
            (AppError::NotFound, "NOT_FOUND", 404),
            (AppError::Conflict("x".into()), "CONFLICT", 409),
            (
                AppError::Unavailable("db".into()),
                "SERVICE_UNAVAILABLE",
                503,
            ),
            (AppError::Internal("boom".into()), "INTERNAL_ERROR", 500),
        ];
        for (err, code, status) in cases {
            assert_eq!(err.code(), code);
            assert_eq!(err.status(), status);
        }
    }

    #[test]
    fn internal_cause_never_reaches_the_public_message() {
        let err = AppError::Internal("password=hunter2 in connection string".into());
        assert!(!err.public_message().contains("hunter2"));
        let err = AppError::Unavailable("postgres://u:secret@host".into());
        assert!(!err.public_message().contains("secret"));
    }

    #[test]
    fn validation_details_are_returned() {
        let err = AppError::Validation(vec![ErrorDetail {
            field: Some("name".into()),
            issue: "required".into(),
        }]);
        assert_eq!(err.details().len(), 1);
    }
}
