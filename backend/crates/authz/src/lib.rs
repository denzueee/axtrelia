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
    /// Organization the grant was issued in. A grant never applies in another organization,
    /// whatever its scope.
    pub organization: Uuid,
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

/// Whether someone holding `grantor` may give (or take away) `role` at `resource` until
/// `expires_at`. Nobody can hand out more than they hold: every permission of the role must be
/// covered by one of the grantor's own grants, at least as wide in scope, restriction and
/// lifetime. This is what stops an organization admin from making an owner.
pub fn may_grant(
    grantor: &[Entitlement],
    role: &roles::Role,
    resource: &ResourcePath,
    expires_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    role.permissions.iter().all(|(permission, restriction)| {
        grantor.iter().any(|held| {
            held.permission == *permission
                && held.organization == resource.organization
                && held.scope.covers(resource)
                && held.restriction.is_none_or(|r| *restriction == Some(r))
                && match held.expires_at {
                    None => true,
                    Some(end) => end > now && expires_at.is_some_and(|wanted| wanted <= end),
                }
        })
    })
}

/// Permissions that govern the organization itself. Taking them away from someone needs the
/// same permissions.
const GOVERNANCE: [Permission; 2] = [
    permissions::ORGANIZATION_MANAGE,
    permissions::SECURITY_POLICY_MANAGE,
];

/// Whether `grantor` may take `role` away, or switch off a member holding it. Removing access
/// is deliberately easier than giving it, so an admin can offboard anyone who does not govern
/// the organization: only the role's [`GOVERNANCE`] permissions must be covered. The owner
/// role is the exception and needs everything it holds, which keeps owners out of reach of
/// anyone who is not their equal.
pub fn may_remove(
    grantor: &[Entitlement],
    role: &roles::Role,
    resource: &ResourcePath,
    expires_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    if role.name == "organization_owner" {
        return may_grant(grantor, role, resource, expires_at, now);
    }
    let governing = roles::Role {
        name: role.name,
        permissions: role
            .permissions
            .iter()
            .filter(|(p, _)| GOVERNANCE.contains(p))
            .copied()
            .collect(),
    };
    may_grant(grantor, &governing, resource, expires_at, now)
}

/// Decides one request. The most informative denial is returned when nothing allows it.
pub fn decide(entitlements: &[Entitlement], request: &Request<'_>) -> Decision {
    let mut best_denial = DenyReason::NoGrant;
    for e in entitlements.iter().filter(|e| {
        e.permission == request.permission
            && e.organization == request.resource.organization
            && e.scope.covers(request.resource)
    }) {
        if e.expires_at.is_some_and(|t| t <= request.now) {
            best_denial = most_informative(best_denial, DenyReason::Expired);
            continue;
        }
        match (e.restriction, request.resource.environment) {
            (Some(Restriction::NonProductionOnly), None) => {
                best_denial = most_informative(best_denial, DenyReason::EnvironmentRequired);
                continue;
            }
            (Some(Restriction::NonProductionOnly), Some((_, EnvironmentKind::Production))) => {
                best_denial = most_informative(best_denial, DenyReason::ProductionNotAllowed);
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

/// Picks the reason that tells the caller the most about why access failed, independent of
/// the order the entitlements were loaded in.
fn most_informative(current: DenyReason, candidate: DenyReason) -> DenyReason {
    fn priority(r: DenyReason) -> u8 {
        match r {
            DenyReason::NoGrant => 0,
            DenyReason::Expired => 1,
            DenyReason::EnvironmentRequired => 2,
            DenyReason::ProductionNotAllowed => 3,
            DenyReason::ApprovalRequired => 4,
        }
    }
    if priority(candidate) > priority(current) {
        candidate
    } else {
        current
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn nobody_can_grant_more_than_they_hold() {
        let org = Uuid::now_v7();
        let now = OffsetDateTime::now_utc();
        let at_org = ResourcePath::organization(org);
        let held = |name: &str, expires_at| {
            roles::find(name)
                .unwrap()
                .expand(org, GrantScope::Organization(org), expires_at)
        };
        let role = |name: &str| roles::find(name).unwrap();

        // The owner can give any default role.
        let owner = held("organization_owner", None);
        for any in roles::default_roles() {
            assert!(may_grant(&owner, &any, &at_org, None, now), "{}", any.name);
        }
        // An admin holds organization.manage but still cannot make an owner.
        let admin = held("organization_admin", None);
        assert!(may_grant(&admin, &role("viewer"), &at_org, None, now));
        assert!(may_grant(
            &admin,
            &role("organization_admin"),
            &at_org,
            None,
            now
        ));
        assert!(!may_grant(
            &admin,
            &role("organization_owner"),
            &at_org,
            None,
            now
        ));
        // A grant restricted to non-production cannot produce an unrestricted one.
        let developer = held("integration_developer", None);
        assert!(may_grant(
            &developer,
            &role("integration_developer"),
            &at_org,
            None,
            now
        ));
        assert!(!may_grant(
            &developer,
            &role("project_admin"),
            &at_org,
            None,
            now
        ));
    }

    #[test]
    fn an_admin_can_offboard_anyone_who_does_not_govern_the_organization() {
        let org = Uuid::now_v7();
        let now = OffsetDateTime::now_utc();
        let at_org = ResourcePath::organization(org);
        let held = |name: &str| {
            roles::find(name)
                .unwrap()
                .expand(org, GrantScope::Organization(org), None)
        };
        let admin = held("organization_admin");
        let owner = held("organization_owner");
        for role in roles::default_roles() {
            let governs = ["organization_owner", "security_administrator"].contains(&role.name);
            assert_eq!(
                may_remove(&admin, &role, &at_org, None, now),
                !governs,
                "{}",
                role.name
            );
            assert!(
                may_remove(&owner, &role, &at_org, None, now),
                "{}",
                role.name
            );
        }
    }

    #[test]
    fn a_temporary_grant_cannot_outlive_itself() {
        let org = Uuid::now_v7();
        let now = OffsetDateTime::now_utc();
        let at_org = ResourcePath::organization(org);
        let end = now + time::Duration::hours(1);
        let owner = roles::find("organization_owner").unwrap().expand(
            org,
            GrantScope::Organization(org),
            Some(end),
        );
        let viewer = roles::find("viewer").unwrap();
        assert!(may_grant(&owner, &viewer, &at_org, Some(end), now));
        assert!(!may_grant(&owner, &viewer, &at_org, None, now));
        let longer = Some(end + time::Duration::seconds(1));
        assert!(!may_grant(&owner, &viewer, &at_org, longer, now));
        // Once expired it grants nothing at all.
        assert!(!may_grant(&owner, &viewer, &at_org, Some(end), end));
    }

    #[test]
    fn a_grant_does_not_reach_outside_its_scope_or_organization() {
        let org = Uuid::now_v7();
        let now = OffsetDateTime::now_utc();
        let project = Uuid::now_v7();
        let admin =
            roles::find("project_admin")
                .unwrap()
                .expand(org, GrantScope::Project(project), None);
        let viewer = roles::find("viewer").unwrap();
        let inside = ResourcePath {
            organization: org,
            workspace: Some(Uuid::now_v7()),
            project: Some(project),
            environment: None,
        };
        assert!(may_grant(&admin, &viewer, &inside, None, now));
        assert!(!may_grant(
            &admin,
            &viewer,
            &ResourcePath::organization(org),
            None,
            now
        ));
        let elsewhere = ResourcePath {
            organization: Uuid::now_v7(),
            ..inside
        };
        assert!(!may_grant(&admin, &viewer, &elsewhere, None, now));
    }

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

    fn role_in(org: Uuid, name: &str, scope: GrantScope) -> Vec<Entitlement> {
        roles::find(name).unwrap().expand(org, scope, None)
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
        let ents = role_in(w.org, "project_admin", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        assert!(check(&ents, DEPLOYMENT_PROMOTE, &res, false).is_allowed());
    }

    #[test]
    fn a_grant_in_another_organization_covers_nothing() {
        let w = world();
        // Issued in another organization, even though the scope names this organization's id.
        let ents = role_in(
            Uuid::now_v7(),
            "organization_owner",
            GrantScope::Organization(w.org),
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
        let ents = role_in(w.org, "project_admin", GrantScope::Project(w.proj_a));
        let own = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        let other = in_env(&w, w.proj_b, w.staging, EnvironmentKind::Staging);
        assert!(check(&ents, CONNECTION_CREATE, &own, false).is_allowed());
        assert!(!check(&ents, CONNECTION_CREATE, &other, false).is_allowed());
    }

    #[test]
    fn integration_developers_work_in_staging_but_not_production() {
        let w = world();
        let ents = role_in(
            w.org,
            "integration_developer",
            GrantScope::Project(w.proj_a),
        );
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
        let ents = role_in(
            w.org,
            "integration_developer",
            GrantScope::Project(w.proj_a),
        );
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
        let ents = role_in(w.org, "operator", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        assert!(check(&ents, WORKFLOW_EXECUTE, &res, false).is_allowed());
        assert!(!check(&ents, INTEGRATION_DESIGN, &res, false).is_allowed());
    }

    #[test]
    fn viewers_never_get_secret_access() {
        let w = world();
        let ents = role_in(w.org, "viewer", GrantScope::Organization(w.org));
        let res = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        for p in [SECRET_MANAGE, SECRET_VIEW_METADATA] {
            assert!(!check(&ents, p, &res, false).is_allowed());
        }
    }

    #[test]
    fn an_expired_grant_is_denied_with_a_clear_reason() {
        let w = world();
        let past = now() - Duration::seconds(1);
        let ents = roles::find("project_admin").unwrap().expand(
            w.org,
            GrantScope::Organization(w.org),
            Some(past),
        );
        let res = ResourcePath::organization(w.org);
        assert_eq!(
            check(&ents, PROJECT_MANAGE, &res, false),
            Decision::Deny(DenyReason::Expired)
        );
    }

    #[test]
    fn a_grant_expiring_exactly_now_is_already_expired() {
        let w = world();
        let ents = roles::find("project_admin").unwrap().expand(
            w.org,
            GrantScope::Organization(w.org),
            Some(now()),
        );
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
        let admin = role_in(w.org, "organization_owner", GrantScope::Organization(w.org));
        assert_eq!(
            check(&admin, DEVICE_COMMAND_WRITE, &res, true),
            Decision::Deny(DenyReason::NoGrant)
        );
        // An explicit grant still needs a recorded approval.
        let explicit = [Entitlement {
            organization: w.org,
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
            w.org,
            GrantScope::Organization(w.org),
            Some(now() - Duration::days(1)),
        );
        ents.extend(role_in(w.org, "viewer", GrantScope::Organization(w.org)));
        assert!(check(&ents, ORGANIZATION_VIEW, &res, false).is_allowed());
    }

    #[test]
    fn permissions_are_never_implied_by_other_permissions() {
        let w = world();
        let ents = role_in(w.org, "project_admin", GrantScope::Organization(w.org));
        let res = ResourcePath::organization(w.org);
        // project_admin may manage projects but nothing says it may delete workspaces.
        assert!(!check(&ents, WORKSPACE_DELETE, &res, false).is_allowed());
    }

    #[test]
    fn a_workspace_or_project_grant_from_another_organization_never_applies() {
        let w = world();
        let foreign_org = Uuid::now_v7();
        // Same workspace and project ids, but the grant was issued in a different organization.
        let ents = role_in(foreign_org, "project_admin", GrantScope::Project(w.proj_a));
        let res = in_env(&w, w.proj_a, w.staging, EnvironmentKind::Staging);
        assert_eq!(
            check(&ents, PROJECT_MANAGE, &res, false),
            Decision::Deny(DenyReason::NoGrant)
        );
        let ents = role_in(foreign_org, "workspace_admin", GrantScope::Workspace(w.ws));
        assert_eq!(
            check(&ents, PROJECT_CREATE, &res, false),
            Decision::Deny(DenyReason::NoGrant)
        );
    }

    #[test]
    fn the_reported_denial_does_not_depend_on_entitlement_order() {
        let w = world();
        let prod = in_env(&w, w.proj_a, w.prod, EnvironmentKind::Production);
        let expired = roles::find("integration_developer").unwrap().expand(
            w.org,
            GrantScope::Project(w.proj_a),
            Some(now() - Duration::days(1)),
        );
        let restricted = role_in(
            w.org,
            "integration_developer",
            GrantScope::Project(w.proj_a),
        );
        let forward: Vec<_> = expired.iter().chain(&restricted).copied().collect();
        let backward: Vec<_> = restricted.iter().chain(&expired).copied().collect();
        let a = check(&forward, DEPLOYMENT_CREATE, &prod, false);
        let b = check(&backward, DEPLOYMENT_CREATE, &prod, false);
        assert_eq!(a, b);
        assert_eq!(a, Decision::Deny(DenyReason::ProductionNotAllowed));
    }
}
