//! Default roles. Custom roles are built from the same permissions at runtime.

use crate::permissions::*;
use crate::{Entitlement, GrantScope, Restriction};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub name: &'static str,
    /// Permission and an optional restriction (`NonProductionOnly` means "S" in docs/04).
    pub permissions: Vec<(Permission, Option<Restriction>)>,
}

impl Role {
    /// Turns the role into entitlements bound to one scope.
    pub fn expand(
        &self,
        organization: Uuid,
        scope: GrantScope,
        expires_at: Option<OffsetDateTime>,
    ) -> Vec<Entitlement> {
        self.permissions
            .iter()
            .map(|(permission, restriction)| Entitlement {
                organization,
                permission: *permission,
                scope,
                restriction: *restriction,
                expires_at,
            })
            .collect()
    }

    pub fn holds(&self, permission: Permission) -> bool {
        self.permissions.iter().any(|(p, _)| *p == permission)
    }
}

const FULL: Option<Restriction> = None;
const S: Option<Restriction> = Some(Restriction::NonProductionOnly);

fn role(name: &'static str, permissions: Vec<(Permission, Option<Restriction>)>) -> Role {
    Role { name, permissions }
}

fn full(perms: &[Permission]) -> Vec<(Permission, Option<Restriction>)> {
    perms.iter().map(|p| (*p, FULL)).collect()
}

fn project_admin_permissions() -> Vec<(Permission, Option<Restriction>)> {
    full(&[
        ORGANIZATION_VIEW,
        PROJECT_MANAGE,
        CONNECTION_VIEW,
        CONNECTION_CREATE,
        CONNECTION_UPDATE,
        CONNECTION_DELETE,
        CONNECTION_TEST,
        SECRET_VIEW_METADATA,
        SECRET_MANAGE,
        INTEGRATION_DESIGN,
        INTEGRATION_TEST,
        INTEGRATION_PUBLISH,
        WORKFLOW_VIEW,
        NOTIFICATION_VIEW,
        WORKFLOW_EXECUTE,
        WORKFLOW_APPROVE,
        DEPLOYMENT_CREATE,
        DEPLOYMENT_PROMOTE,
        DEPLOYMENT_ROLLBACK,
        DEVICE_VIEW,
        DEVICE_MANAGE,
        DEVICE_COMMAND_READ,
        API_PUBLISH,
        API_CONSUMER_MANAGE,
        NOTIFICATION_MANAGE,
        NOTIFICATION_TEST,
        RUNTIME_VIEW,
        RUNTIME_MANAGE,
    ])
}

pub fn default_roles() -> Vec<Role> {
    let mut owner = full(&[
        ORGANIZATION_MANAGE,
        WORKSPACE_CREATE,
        WORKSPACE_DELETE,
        PROJECT_CREATE,
        AUDIT_VIEW,
        SECURITY_POLICY_MANAGE,
    ]);
    owner.extend(project_admin_permissions());

    let org_admin = full(&[
        ORGANIZATION_VIEW,
        ORGANIZATION_MANAGE,
        WORKSPACE_CREATE,
        WORKSPACE_DELETE,
        PROJECT_CREATE,
        PROJECT_MANAGE,
        CONNECTION_VIEW,
        CONNECTION_CREATE,
        CONNECTION_UPDATE,
        CONNECTION_DELETE,
        CONNECTION_TEST,
        SECRET_VIEW_METADATA,
        INTEGRATION_DESIGN,
        INTEGRATION_TEST,
        INTEGRATION_PUBLISH,
        WORKFLOW_VIEW,
        NOTIFICATION_VIEW,
        WORKFLOW_EXECUTE,
        DEPLOYMENT_CREATE,
        DEPLOYMENT_ROLLBACK,
        DEVICE_VIEW,
        DEVICE_MANAGE,
        DEVICE_COMMAND_READ,
        API_PUBLISH,
        API_CONSUMER_MANAGE,
        NOTIFICATION_MANAGE,
        NOTIFICATION_TEST,
        RUNTIME_VIEW,
        RUNTIME_MANAGE,
        AUDIT_VIEW,
    ]);

    let mut workspace_admin = project_admin_permissions();
    workspace_admin.push((PROJECT_CREATE, FULL));

    let integration_developer = vec![
        (ORGANIZATION_VIEW, FULL),
        (CONNECTION_VIEW, FULL),
        (CONNECTION_CREATE, S),
        (CONNECTION_UPDATE, S),
        (CONNECTION_DELETE, S),
        (CONNECTION_TEST, S),
        (SECRET_VIEW_METADATA, FULL),
        (SECRET_MANAGE, S),
        (INTEGRATION_DESIGN, FULL),
        (INTEGRATION_TEST, S),
        (INTEGRATION_PUBLISH, S),
        (WORKFLOW_VIEW, FULL),
        (NOTIFICATION_VIEW, FULL),
        (WORKFLOW_EXECUTE, S),
        (DEPLOYMENT_CREATE, S),
        (DEVICE_VIEW, FULL),
        (DEVICE_MANAGE, S),
        (DEVICE_COMMAND_READ, FULL),
        (NOTIFICATION_MANAGE, S),
        (NOTIFICATION_TEST, S),
        (RUNTIME_VIEW, FULL),
        (RUNTIME_MANAGE, S),
    ];

    let operator = vec![
        (ORGANIZATION_VIEW, FULL),
        (CONNECTION_VIEW, FULL),
        (CONNECTION_TEST, S),
        (WORKFLOW_VIEW, FULL),
        (NOTIFICATION_VIEW, FULL),
        (WORKFLOW_EXECUTE, FULL),
        (DEPLOYMENT_ROLLBACK, FULL),
        (DEVICE_VIEW, FULL),
        (DEVICE_COMMAND_READ, FULL),
        (NOTIFICATION_TEST, S),
        (RUNTIME_VIEW, FULL),
    ];

    vec![
        role("organization_owner", owner),
        role("organization_admin", org_admin),
        role("workspace_admin", workspace_admin),
        role("project_admin", project_admin_permissions()),
        role("integration_developer", integration_developer),
        role("operator", operator),
        role(
            "security_administrator",
            full(&[
                ORGANIZATION_VIEW,
                CONNECTION_VIEW,
                SECRET_VIEW_METADATA,
                SECRET_MANAGE,
                WORKFLOW_APPROVE,
                AUDIT_VIEW,
                SECURITY_POLICY_MANAGE,
            ]),
        ),
        role(
            "auditor",
            full(&[
                ORGANIZATION_VIEW,
                CONNECTION_VIEW,
                SECRET_VIEW_METADATA,
                DEVICE_VIEW,
                WORKFLOW_VIEW,
                NOTIFICATION_VIEW,
                RUNTIME_VIEW,
                AUDIT_VIEW,
            ]),
        ),
        role(
            "analyst",
            full(&[
                ORGANIZATION_VIEW,
                CONNECTION_VIEW,
                DEVICE_VIEW,
                DEVICE_COMMAND_READ,
                WORKFLOW_VIEW,
                NOTIFICATION_VIEW,
                RUNTIME_VIEW,
            ]),
        ),
        role(
            "viewer",
            full(&[
                ORGANIZATION_VIEW,
                CONNECTION_VIEW,
                DEVICE_VIEW,
                WORKFLOW_VIEW,
                NOTIFICATION_VIEW,
                RUNTIME_VIEW,
            ]),
        ),
    ]
}

pub fn find(name: &str) -> Option<Role> {
    default_roles().into_iter().find(|r| r.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn get(name: &str) -> Role {
        find(name).unwrap()
    }

    #[test]
    fn role_names_are_unique() {
        let roles = default_roles();
        let names: HashSet<_> = roles.iter().map(|r| r.name).collect();
        assert_eq!(names.len(), roles.len());
    }

    #[test]
    fn no_role_lists_a_permission_twice() {
        for r in default_roles() {
            let set: HashSet<_> = r.permissions.iter().map(|(p, _)| *p).collect();
            assert_eq!(set.len(), r.permissions.len(), "duplicate in {}", r.name);
        }
    }

    #[test]
    fn every_permission_is_held_by_some_role_unless_never_by_default() {
        let roles = default_roles();
        for p in CATALOGUE {
            let held = roles.iter().any(|r| r.holds(*p));
            assert_eq!(held, !NEVER_BY_DEFAULT.contains(p), "{}", p.as_str());
        }
    }

    #[test]
    fn nobody_holds_device_write_by_default() {
        assert!(
            default_roles()
                .iter()
                .all(|r| !r.holds(DEVICE_COMMAND_WRITE))
        );
    }

    #[test]
    fn viewers_never_touch_secrets_in_any_form() {
        let viewer = get("viewer");
        assert!(!viewer.holds(SECRET_MANAGE) && !viewer.holds(SECRET_VIEW_METADATA));
    }

    #[test]
    fn integration_developers_cannot_promote_or_approve_and_are_limited_to_non_production() {
        let dev = get("integration_developer");
        assert!(!dev.holds(DEPLOYMENT_PROMOTE) && !dev.holds(WORKFLOW_APPROVE));
        for p in [
            CONNECTION_CREATE,
            INTEGRATION_PUBLISH,
            DEPLOYMENT_CREATE,
            SECRET_MANAGE,
        ] {
            let entry = dev.permissions.iter().find(|(q, _)| *q == p).unwrap();
            assert_eq!(
                entry.1,
                Some(Restriction::NonProductionOnly),
                "{}",
                p.as_str()
            );
        }
    }

    #[test]
    fn operators_cannot_change_definitions() {
        let op = get("operator");
        for p in [
            INTEGRATION_DESIGN,
            INTEGRATION_PUBLISH,
            CONNECTION_CREATE,
            CONNECTION_UPDATE,
            DEPLOYMENT_CREATE,
        ] {
            assert!(!op.holds(p), "{}", p.as_str());
        }
    }

    #[test]
    fn only_owner_and_project_roles_promote_to_production() {
        let holders: HashSet<_> = default_roles()
            .iter()
            .filter(|r| r.holds(DEPLOYMENT_PROMOTE))
            .map(|r| r.name)
            .collect();
        assert_eq!(
            holders,
            HashSet::from(["organization_owner", "workspace_admin", "project_admin"])
        );
    }

    #[test]
    fn auditors_are_read_only() {
        let auditor = get("auditor");
        for p in CATALOGUE {
            if auditor.holds(*p) {
                let n = p.as_str();
                assert!(n.ends_with("view") || n.ends_with("view_metadata"), "{n}");
            }
        }
    }
}
