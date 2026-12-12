//! What every endpoint requires, declared next to its route and enforced before its handler.
//!
//! [`ApiRouter::endpoint`] is the only way to add a route to the protected API and it cannot be
//! called without an [`Access`], so an endpoint with no declared permission does not compile.
//! The same declarations are listed by [`ApiRouter::endpoints`], from which the negative tests
//! are generated.

use std::sync::Arc;

use audit::{AuditEvent, Outcome};
use authz::permissions::ORGANIZATION_VIEW;
use authz::{Decision, Entitlement, Permission, Request as AccessRequest, ResourcePath};
use axum::Router;
use axum::extract::{FromRequestParts, RawPathParams, Request, State};
use axum::handler::Handler;
use axum::http::request::Parts;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::Response;
use axum::routing::{MethodFilter, on};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{AppError, OrganizationId, ProjectId, TenantContext, WorkspaceId};
use tenancy::memberships::{self, MembershipStatus};
use tenancy::{entitlements, resources};
use time::OffsetDateTime;

use crate::caller::{Caller, require_caller};
use crate::error::{ApiError, current_request_id};
use crate::http::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Any signed-in user. No organization is involved.
    SignedIn,
    /// An active member of the organization in the path. A workspace or project in the path
    /// must also be visible to the member; lists are filtered by the handler.
    Member,
    /// A member who holds this permission on the resource named by the path.
    Requires(Permission),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Get,
    Post,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub verb: Verb,
    /// Path below `/api/v1`, with `{org}`, `{ws}` and `{project}` placeholders.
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

    /// Whether the user may see `node`: it holds `organization.view` on the node itself or on
    /// something below it, so a grant on one project also makes its workspace listable.
    pub fn can_see(&self, node: &ResourcePath, tree: &[ResourcePath]) -> bool {
        std::iter::once(node)
            .chain(tree.iter().filter(|other| is_within(other, node)))
            .any(|path| self.decide(ORGANIZATION_VIEW, path).is_allowed())
    }
}

/// Whether `path` is `node` or lies below it.
fn is_within(path: &ResourcePath, node: &ResourcePath) -> bool {
    path.organization == node.organization
        && node.workspace.is_none_or(|w| path.workspace == Some(w))
        && node.project.is_none_or(|p| path.project == Some(p))
        && node.environment.is_none_or(|e| path.environment == Some(e))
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
    params: RawPathParams,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if access != Access::SignedIn {
        let caller = request
            .extensions()
            .get::<Caller>()
            .cloned()
            .ok_or(AppError::Unauthenticated)?;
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
    let resource = match (workspace, project) {
        (workspace, Some(project)) => {
            let path = resources::project(&mut tx, organization, project).await?;
            if workspace.is_some_and(|w| path.workspace != Some(w.0)) {
                return Err(AppError::NotFound.into());
            }
            path
        }
        (Some(workspace), None) => resources::workspace(&mut tx, organization, workspace).await?,
        (None, None) => resources::organization(organization),
    };
    let tenant = Tenant {
        rls,
        organization,
        resource,
        entitlements: entitlements::load(&mut tx, organization, user.id)
            .await?
            .into(),
    };

    match access {
        Access::SignedIn => {}
        Access::Member => {
            let below_organization = tenant.resource.workspace.is_some();
            if below_organization {
                let tree = resources::tree(&mut tx, organization).await?;
                if !tenant.can_see(&tenant.resource, &tree) {
                    return Err(AppError::NotFound.into());
                }
            }
        }
        Access::Requires(permission) => {
            if let Decision::Deny(reason) = tenant.decide(permission, &tenant.resource) {
                audit::record(
                    &mut tx,
                    &AuditEvent {
                        organization_id: organization,
                        actor_type: "user",
                        actor_id: Some(user.id.0),
                        action: "authorization.denied",
                        resource_type: None,
                        resource_id: None,
                        outcome: Outcome::Denied,
                        request_id: Some(&current_request_id()),
                        detail: Some(serde_json::json!({
                            "permission": permission.as_str(),
                            "reason": format!("{reason:?}"),
                        })),
                    },
                )
                .await?;
                tx.commit().await?;
                return Err(AppError::PermissionDenied.into());
            }
        }
    }
    Ok(tenant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn path(workspace: Option<Uuid>, project: Option<Uuid>) -> ResourcePath {
        ResourcePath {
            organization: Uuid::nil(),
            workspace,
            project,
            environment: None,
        }
    }

    #[test]
    fn a_node_contains_itself_and_what_is_below_it_only() {
        let (ws, other, prj) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let workspace = path(Some(ws), None);
        assert!(is_within(&workspace, &workspace));
        assert!(is_within(&path(Some(ws), Some(prj)), &workspace));
        assert!(!is_within(&path(Some(other), Some(prj)), &workspace));
        assert!(!is_within(&path(None, None), &workspace));
    }
}
