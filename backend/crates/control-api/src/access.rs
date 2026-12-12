//! What every endpoint requires, declared next to its route and enforced before its handler.
//!
//! [`ApiRouter::endpoint`] is the only way to add a route to the protected API and it cannot be
//! called without an [`Access`], so an endpoint with no declared permission does not compile.
//! The same declarations are listed by [`ApiRouter::endpoints`], from which the negative tests
//! are generated.

use std::collections::HashSet;
use std::sync::Arc;

use audit::{AuditEvent, Outcome};
use authz::permissions::ORGANIZATION_VIEW;
use authz::{Decision, Entitlement, Permission, Request as AccessRequest, ResourcePath};
use axum::Router;
use axum::extract::rejection::RawPathParamsRejection;
use axum::extract::{FromRequestParts, RawPathParams, Request, State};
use axum::handler::Handler;
use axum::http::request::Parts;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::Response;
use axum::routing::{MethodFilter, on};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{
    AppError, EnvironmentId, OrganizationId, ProjectId, TenantContext, WorkspaceId,
};
use sqlx::PgConnection;
use tenancy::memberships::{self, MembershipStatus};
use tenancy::{entitlements, resources};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::caller::{Caller, require_caller};
use crate::error::{ApiError, current_request_id};
use crate::http::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Any signed-in user. No organization is involved.
    SignedIn,
    /// An active member of the organization in the path. A workspace, project or environment
    /// in the path must also be visible to the member; lists are filtered by the handler.
    Member,
    /// A member who holds this permission on the resource named by the path.
    Requires(Permission),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
    Patch,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub verb: Verb,
    /// Path below `/api/v1`, with `{org}`, `{ws}`, `{project}` and `{env}` placeholders.
    pub path: &'static str,
    pub access: Access,
}

pub struct ApiRouter {
    state: AppState,
    router: Router<AppState>,
    endpoints: Vec<Endpoint>,
}

impl ApiRouter {
    pub fn new(state: AppState) -> Self {
        Self {
            state,
            router: Router::new(),
            endpoints: Vec::new(),
        }
    }

    pub fn endpoint<H, T>(
        mut self,
        verb: Verb,
        path: &'static str,
        access: Access,
        handler: H,
    ) -> Self
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        let filter = match verb {
            Verb::Get => MethodFilter::GET,
            Verb::Post => MethodFilter::POST,
            Verb::Patch => MethodFilter::PATCH,
            Verb::Delete => MethodFilter::DELETE,
        };
        let guard = from_fn_with_state((self.state.clone(), access), authorize);
        self.router = self
            .router
            .route(path, on(filter, handler).route_layer(guard));
        self.endpoints.push(Endpoint { verb, path, access });
        self
    }

    pub fn endpoints(&self) -> &[Endpoint] {
        &self.endpoints
    }

    /// Authentication wraps every route; `route_layer` keeps unknown paths a plain 404.
    pub fn into_router(self) -> Router<AppState> {
        self.router
            .route_layer(from_fn_with_state(self.state, require_caller))
    }
}

/// The proven organization of a request, available to `Member` and `Requires` handlers.
#[derive(Debug, Clone)]
pub struct Tenant {
    /// Open every transaction of the request with this.
    pub rls: RlsContext,
    pub organization: OrganizationId,
    /// The resource named by the path.
    pub resource: ResourcePath,
    entitlements: Arc<[Entitlement]>,
}

impl Tenant {
    /// Whether the caller holds `permission` on the resource of the path, for handlers that
    /// need a second permission besides the declared one.
    pub fn allows(&self, permission: Permission) -> Decision {
        self.decide(permission, &self.resource)
    }

    fn decide(&self, permission: Permission, resource: &ResourcePath) -> Decision {
        authz::decide(
            &self.entitlements,
            &AccessRequest {
                permission,
                resource,
                now: OffsetDateTime::now_utc(),
                approved: false,
            },
        )
    }

    /// The nodes of the organization this user may see; see [`visible_nodes`].
    pub fn visible(&self, tree: &[ResourcePath]) -> HashSet<Uuid> {
        visible_nodes(
            &self.entitlements,
            self.organization.0,
            tree,
            OffsetDateTime::now_utc(),
        )
    }
}

/// The id of the node a path points at.
pub fn node_id(path: &ResourcePath) -> Uuid {
    path.environment
        .map(|(id, _)| id)
        .or(path.project)
        .or(path.workspace)
        .unwrap_or(path.organization)
}

/// Ids of every node the user may see: those on which it holds `organization.view`, and all
/// their ancestors, so a grant on one project also makes its workspace and organization
/// listable. Computed once per request.
fn visible_nodes(
    entitlements: &[Entitlement],
    organization: Uuid,
    tree: &[ResourcePath],
    now: OffsetDateTime,
) -> HashSet<Uuid> {
    let mut visible = HashSet::new();
    for path in std::iter::once(&ResourcePath::organization(organization)).chain(tree) {
        let request = AccessRequest {
            permission: ORGANIZATION_VIEW,
            resource: path,
            now,
            approved: false,
        };
        if authz::decide(entitlements, &request).is_allowed() {
            visible.insert(path.organization);
            visible.extend(path.workspace);
            visible.extend(path.project);
            visible.extend(path.environment.map(|(id, _)| id));
        }
    }
    visible
}

impl<S: Send + Sync> FromRequestParts<S> for Tenant {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Tenant>()
            .cloned()
            .ok_or_else(|| ApiError(AppError::PermissionDenied))
    }
}

async fn authorize(
    State((state, access)): State<(AppState, Access)>,
    params: Result<RawPathParams, RawPathParamsRejection>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if access != Access::SignedIn {
        let caller = request
            .extensions()
            .get::<Caller>()
            .cloned()
            .ok_or(AppError::Unauthenticated)?;
        // A path that cannot even be decoded names nothing.
        let params = params.map_err(|_| AppError::NotFound)?;
        let tenant = resolve(&state, &caller, &params, access).await?;
        request.extensions_mut().insert(tenant);
    }
    Ok(next.run(request).await)
}

fn param<'a>(params: &'a RawPathParams, name: &str) -> Option<&'a str> {
    params
        .iter()
        .find_map(|(key, value)| (key == name).then_some(value))
}

/// Proves the membership named by the path, finds the resource and checks the access.
/// Anything that does not exist for this caller is `404`, so existence is not revealed.
async fn resolve(
    state: &AppState,
    caller: &Caller,
    params: &RawPathParams,
    access: Access,
) -> Result<Tenant, ApiError> {
    let organization = param(params, "org")
        .and_then(OrganizationId::from_public)
        .ok_or(AppError::NotFound)?;
    let workspace = param(params, "ws")
        .map(|v| WorkspaceId::from_public(v).ok_or(AppError::NotFound))
        .transpose()?;
    let project = param(params, "project")
        .map(|v| ProjectId::from_public(v).ok_or(AppError::NotFound))
        .transpose()?;

    let environment = param(params, "env")
        .map(|v| EnvironmentId::from_public(v).ok_or(AppError::NotFound))
        .transpose()?;

    let user = &caller.user;
    let identity = RlsContext::identity(user.subject.clone(), user.id.0);
    let mut tx = begin(&state.pool, &identity).await?;
    let member = memberships::for_user(&mut tx, user.id)
        .await?
        .into_iter()
        .any(|m| m.organization_id == organization && m.status == MembershipStatus::Active);
    drop(tx);
    if !member {
        return Err(AppError::NotFound.into());
    }

    let rls = RlsContext::member(
        user.subject.clone(),
        user.id.0,
        TenantContext::from_authenticated(organization),
    );
    let mut tx = begin(&state.pool, &rls).await?;
    let resource = match (workspace, project, environment) {
        (workspace, project, Some(environment)) => {
            let path = resources::environment(&mut tx, organization, environment).await?;
            // The environment must belong to the project, and workspace, the path names.
            if project.is_some_and(|p| path.project != Some(p.0))
                || workspace.is_some_and(|w| path.workspace != Some(w.0))
            {
                return Err(AppError::NotFound.into());
            }
            path
        }
        (workspace, Some(project), None) => {
            let path = resources::project(&mut tx, organization, project).await?;
            if workspace.is_some_and(|w| path.workspace != Some(w.0)) {
                return Err(AppError::NotFound.into());
            }
            path
        }
        (Some(workspace), None, None) => {
            resources::workspace(&mut tx, organization, workspace).await?
        }
        (None, None, None) => resources::organization(organization),
    };
    let tenant = Tenant {
        rls,
        organization,
        resource,
        entitlements: entitlements::load(&mut tx, organization, user.id)
            .await?
            .into(),
    };

    let permission = match access {
        Access::SignedIn => return Ok(tenant),
        Access::Member => None,
        Access::Requires(permission) => Some(permission),
    };
    let denial = permission.and_then(|p| match tenant.decide(p, &tenant.resource) {
        Decision::Deny(reason) => Some((p, reason)),
        Decision::Allow => None,
    });
    // A node the user cannot see must look exactly like one that does not exist. This also
    // applies to a refused write below the organization; at the organization itself the
    // member already knows it exists, so a refused write there stays a plain 403.
    let below_organization = tenant.resource.workspace.is_some();
    let hidden = if permission.is_none() || (denial.is_some() && below_organization) {
        let tree = resources::tree(&mut tx, organization).await?;
        !tenant.visible(&tree).contains(&node_id(&tenant.resource))
    } else {
        false
    };

    let refusal = match (denial, hidden) {
        (Some((p, reason)), true) => Some((p, format!("{reason:?}"), AppError::NotFound)),
        (Some((p, reason)), false) => Some((p, format!("{reason:?}"), AppError::PermissionDenied)),
        (None, true) => Some((
            ORGANIZATION_VIEW,
            "NotVisible".to_string(),
            AppError::NotFound,
        )),
        (None, false) => None,
    };
    if let Some((permission, reason, error)) = refusal {
        audit_refusal(&mut tx, &tenant, user.id.0, permission, &reason).await?;
        tx.commit().await?;
        return Err(error.into());
    }
    Ok(tenant)
}

pub(crate) async fn audit_refusal(
    conn: &mut PgConnection,
    tenant: &Tenant,
    user: Uuid,
    permission: Permission,
    reason: &str,
) -> Result<(), ApiError> {
    let resource = &tenant.resource;
    let resource_type = match (resource.environment, resource.project, resource.workspace) {
        (Some(_), _, _) => "environment",
        (None, Some(_), _) => "project",
        (None, None, Some(_)) => "workspace",
        (None, None, None) => "organization",
    };
    audit::record(
        conn,
        &AuditEvent {
            organization_id: tenant.organization,
            actor_type: "user",
            actor_id: Some(user),
            action: "authorization.denied",
            resource_type: Some(resource_type),
            resource_id: Some(node_id(&tenant.resource)),
            outcome: Outcome::Denied,
            request_id: Some(&current_request_id()),
            detail: Some(serde_json::json!({
                "permission": permission.as_str(),
                "reason": reason,
            })),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use authz::GrantScope;

    fn path(workspace: Uuid, project: Option<Uuid>) -> ResourcePath {
        ResourcePath {
            organization: Uuid::nil(),
            workspace: Some(workspace),
            project,
            environment: None,
        }
    }

    #[test]
    fn a_project_grant_shows_the_project_and_its_ancestors_only() {
        let (ws, other_ws, mine, theirs) = (
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
            Uuid::now_v7(),
        );
        let tree = [
            path(ws, None),
            path(ws, Some(mine)),
            path(ws, Some(theirs)),
            path(other_ws, None),
        ];
        let viewer = authz::roles::find("viewer")
            .map(|role| role.expand(Uuid::nil(), GrantScope::Project(mine), None));
        let visible = visible_nodes(
            &viewer.unwrap_or_default(),
            Uuid::nil(),
            &tree,
            OffsetDateTime::now_utc(),
        );
        assert_eq!(visible, HashSet::from([Uuid::nil(), ws, mine]));
    }

    #[test]
    fn without_a_grant_not_even_the_organization_is_visible() {
        let visible = visible_nodes(&[], Uuid::nil(), &[], OffsetDateTime::now_utc());
        assert!(visible.is_empty());
    }
}
