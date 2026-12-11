//! Authorization decisions. Pure logic: no database, no clock of its own, no I/O.
//!
//! The server loads a principal's entitlements, describes the resource being touched and
//! asks [`decide`]. Anything not explicitly allowed is denied.

pub mod permissions;
pub mod roles;

use time::OffsetDateTime;
use uuid::Uuid;

pub use permissions::Permission;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvironmentKind {
    Development,
    Staging,
    Production,
}

/// Where a resource sits in the software hierarchy. Outer levels are always present when
/// inner ones are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourcePath {
    pub organization: Uuid,
    pub workspace: Option<Uuid>,
    pub project: Option<Uuid>,
    pub environment: Option<(Uuid, EnvironmentKind)>,
}

impl ResourcePath {
    pub fn organization(organization: Uuid) -> Self {
        Self {
            organization,
            workspace: None,
            project: None,
            environment: None,
        }
    }
}

/// The hierarchy node a grant is bound to. A grant covers its node and everything below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantScope {
    Organization(Uuid),
    Workspace(Uuid),
    Project(Uuid),
    Environment(Uuid),
}

impl GrantScope {
    fn covers(&self, path: &ResourcePath) -> bool {
        match *self {
            GrantScope::Organization(id) => id == path.organization,
            GrantScope::Workspace(id) => path.workspace == Some(id),
            GrantScope::Project(id) => path.project == Some(id),
            GrantScope::Environment(id) => path.environment.map(|(e, _)| e) == Some(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Restriction {
    /// Only valid on a resource inside a known non-production environment.
    NonProductionOnly,
}

/// One permission granted at one scope, as loaded from role bindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entitlement {
    pub permission: Permission,
    pub scope: GrantScope,
    pub restriction: Option<Restriction>,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub permission: Permission,
    pub resource: &'a ResourcePath,
    pub now: OffsetDateTime,
    /// A second person approved this specific action. Required for sensitive permissions.
    pub approved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    NoGrant,
    Expired,
    /// The grant is limited to non-production and the target is production.
    ProductionNotAllowed,
    /// The grant is limited to non-production and the target environment is unknown.
    EnvironmentRequired,
    ApprovalRequired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(DenyReason),
}

impl Decision {
    pub fn is_allowed(&self) -> bool {
        matches!(self, Decision::Allow)
    }
}

/// Decides one request. The most informative denial is returned when nothing allows it.
pub fn decide(entitlements: &[Entitlement], request: &Request<'_>) -> Decision {
    let mut best_denial = DenyReason::NoGrant;
    for e in entitlements
        .iter()
        .filter(|e| e.permission == request.permission && e.scope.covers(request.resource))
    {
        if e.expires_at.is_some_and(|t| t <= request.now) {
            best_denial = rank(best_denial, DenyReason::Expired);
            continue;
        }
        match (e.restriction, request.resource.environment) {
            (Some(Restriction::NonProductionOnly), None) => {
                best_denial = rank(best_denial, DenyReason::EnvironmentRequired);
                continue;
            }
            (Some(Restriction::NonProductionOnly), Some((_, EnvironmentKind::Production))) => {
                best_denial = rank(best_denial, DenyReason::ProductionNotAllowed);
                continue;
            }
            _ => {}
        }
        if permissions::REQUIRES_APPROVAL.contains(&request.permission) && !request.approved {
            return Decision::Deny(DenyReason::ApprovalRequired);
        }
        return Decision::Allow;
    }
    Decision::Deny(best_denial)
}

fn rank(current: DenyReason, candidate: DenyReason) -> DenyReason {
    if current == DenyReason::NoGrant {
        candidate
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::*;
    use time::Duration;

    fn now() -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::days(20_000)
    }

    struct World {
        org: Uuid,
        ws: Uuid,
        proj_a: Uuid,
        proj_b: Uuid,
        staging: Uuid,
        prod: Uuid,
    }

    fn world() -> World {
        World {
            org: Uuid::now_v7(),
            ws: Uuid::now_v7(),
            proj_a: Uuid::now_v7(),
            proj_b: Uuid::now_v7(),
            staging: Uuid::now_v7(),
            prod: Uuid::now_v7(),
        }
    }

    fn in_env(w: &World, project: Uuid, env: Uuid, kind: EnvironmentKind) -> ResourcePath {
        ResourcePath {
            organization: w.org,
            workspace: Some(w.ws),
            project: Some(project),
            environment: Some((env, kind)),
        }
    }

    fn check(
        ents: &[Entitlement],
        perm: Permission,
        res: &ResourcePath,
        approved: bool,
    ) -> Decision {
        decide(
            ents,
            &Request {
                permission: perm,
                resource: res,
                now: now(),
                approved,
            },
        )
    }

    fn role_at(name: &str, scope: GrantScope) -> Vec<Entitlement> {
        roles::find(name).unwrap().expand(scope, None)
    }

    #[test]
    fn nothing_is_allowed_without_a_grant() {
        let w = world();
        let res = ResourcePath::organization(w.org);
        assert_eq!(
            check(&[], ORGANIZATION_VIEW, &res, false),
            Decision::Deny(DenyReason::NoGrant)
        );
    }

    #[test]
    fn an_organization_grant_covers_everything_below_it() {
        let w = world();
        let ents = role_at("project_admin", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        assert!(check(&ents, DEPLOYMENT_PROMOTE, &res, false).is_allowed());
    }

    #[test]
    fn a_grant_in_another_organization_covers_nothing() {
        let w = world();
        let ents = role_at(
            "organization_owner",
            GrantScope::Organization(Uuid::now_v7()),
        );
        let res = ResourcePath::organization(w.org);
        assert_eq!(
            check(&ents, ORGANIZATION_MANAGE, &res, false),
            Decision::Deny(DenyReason::NoGrant)
        );
    }

    #[test]
    fn a_project_grant_does_not_reach_a_sibling_project() {
        let w = world();
        let ents = role_at("project_admin", GrantScope::Project(w.proj_a));
        let own = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        let other = in_env(&w, w.proj_b, w.staging, EnvironmentKind::Staging);
        assert!(check(&ents, CONNECTION_CREATE, &own, false).is_allowed());
        assert!(!check(&ents, CONNECTION_CREATE, &other, false).is_allowed());
    }

    #[test]
    fn integration_developers_work_in_staging_but_not_production() {
        let w = world();
        let ents = role_at("integration_developer", GrantScope::Project(w.proj_a));
        let staging = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        let prod = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        assert!(check(&ents, DEPLOYMENT_CREATE, &staging, false).is_allowed());
        assert_eq!(
            check(&ents, DEPLOYMENT_CREATE, &prod, false),
            Decision::Deny(DenyReason::ProductionNotAllowed)
        );
        assert_eq!(
            check(&ents, DEPLOYMENT_PROMOTE, &prod, false),
            Decision::Deny(DenyReason::NoGrant)
        );
    }

    #[test]
    fn a_restricted_grant_fails_closed_when_the_environment_is_unknown() {
        let w = world();
        let ents = role_at("integration_developer", GrantScope::Project(w.proj_a));
        let project_level = ResourcePath {
            organization: w.org,
            workspace: Some(w.ws),
            project: Some(w.proj_a),
            environment: None,
        };
        assert_eq!(
            check(&ents, CONNECTION_CREATE, &project_level, false),
            Decision::Deny(DenyReason::EnvironmentRequired)
        );
    }

    #[test]
    fn operators_run_workflows_but_cannot_design_them() {
        let w = world();
        let ents = role_at("operator", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        assert!(check(&ents, WORKFLOW_EXECUTE, &res, false).is_allowed());
        assert!(!check(&ents, INTEGRATION_DESIGN, &res, false).is_allowed());
    }

    #[test]
    fn viewers_never_get_secret_access() {
        let w = world();
        let ents = role_at("viewer", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        for p in [SECRET_MANAGE, SECRET_VIEW_METADATA] {
            assert!(!check(&ents, p, &res, false).is_allowed());
        }
    }

    #[test]
    fn an_expired_grant_is_denied_with_a_clear_reason() {
        let w = world();
        let past = now() - Duration::seconds(1);
        let ents = roles::find("project_admin")
            .unwrap()
            .expand(GrantScope::Organization(w.org), Some(past));
        let res = ResourcePath::organization(w.org);
        assert_eq!(
            check(&ents, PROJECT_MANAGE, &res, false),
            Decision::Deny(DenyReason::Expired)
        );
    }

    #[test]
    fn a_grant_expiring_exactly_now_is_already_expired() {
        let w = world();
        let ents = roles::find("project_admin")
            .unwrap()
            .expand(GrantScope::Organization(w.org), Some(now()));
        assert!(
            !check(
                &ents,
                PROJECT_MANAGE,
                &ResourcePath::organization(w.org),
                false
            )
            .is_allowed()
        );
    }

    #[test]
    fn device_writes_need_an_explicit_grant_and_an_approval() {
        let w = world();
        let res = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        // No default role carries it.
        let admin = role_at("organization_owner", GrantScope::Organization(w.org));
        assert_eq!(
            check(&admin, DEVICE_COMMAND_WRITE, &res, true),
            Decision::Deny(DenyReason::NoGrant)
        );
        // An explicit grant still needs a recorded approval.
        let explicit = [Entitlement {
            permission: DEVICE_COMMAND_WRITE,
            scope: GrantScope::Project(w.proj_a),
            restriction: None,
            expires_at: None,
        }];
        assert_eq!(
            check(&explicit, DEVICE_COMMAND_WRITE, &res, false),
            Decision::Deny(DenyReason::ApprovalRequired)
        );
        assert!(check(&explicit, DEVICE_COMMAND_WRITE, &res, true).is_allowed());
    }

    #[test]
    fn a_valid_grant_wins_over_an_expired_one() {
        let w = world();
        let res = ResourcePath::organization(w.org);
        let mut ents = roles::find("viewer").unwrap().expand(
            GrantScope::Organization(w.org),
            Some(now() - Duration::days(1)),
        );
        ents.extend(role_at("viewer", GrantScope::Organization(w.org)));
        assert!(check(&ents, ORGANIZATION_VIEW, &res, false).is_allowed());
    }

    #[test]
    fn permissions_are_never_implied_by_other_permissions() {
        let w = world();
        let ents = role_at("project_admin", GrantScope::Organization(w.org));
        let res = ResourcePath::organization(w.org);
        // project_admin may manage projects but nothing says it may delete workspaces.
        assert!(!check(&ents, WORKSPACE_DELETE, &res, false).is_allowed());
    }
}
