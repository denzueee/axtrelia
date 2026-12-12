//! Version 1 of the public API. Every route is declared in [`api`] together with the access
//! it requires.

mod audit;
pub(crate) mod connections;
mod deployments;
mod devices;
mod members;
mod notifications;
mod runtimes;
mod workflows;

use authz::EnvironmentKind;
use authz::permissions::{
    AUDIT_VIEW, CONNECTION_CREATE, CONNECTION_DELETE, CONNECTION_TEST, CONNECTION_UPDATE,
    CONNECTION_VIEW, DEPLOYMENT_CREATE, DEPLOYMENT_ROLLBACK, DEVICE_COMMAND_READ, DEVICE_MANAGE,
    DEVICE_VIEW, INTEGRATION_DESIGN, NOTIFICATION_TEST, NOTIFICATION_VIEW, ORGANIZATION_MANAGE,
    PROJECT_CREATE, PROJECT_MANAGE, RUNTIME_MANAGE, RUNTIME_VIEW, WORKFLOW_APPROVE,
    WORKFLOW_EXECUTE, WORKFLOW_VIEW, WORKSPACE_CREATE,
};
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{AppError, OrganizationId, ProjectId, TenantContext, WorkspaceId};
use tenancy::memberships;
use tenancy::{Actor, hierarchy, organizations, resources};

use crate::access::{Access, ApiRouter, Tenant, Verb};
use crate::caller::Caller;
use crate::error::{ApiError, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, clean_name};

const CONNECTORS: &str = "/organizations/{org}/connectors";
const MEMBERS: &str = "/organizations/{org}/members";
const MEMBER_STATUS: &str = "/organizations/{org}/members/{member}/status";
const BINDINGS: &str = "/organizations/{org}/members/{member}/role-bindings";
const BINDING: &str = "/organizations/{org}/members/{member}/role-bindings/{binding}";
const ROLES: &str = "/organizations/{org}/roles";
const AUDIT: &str = "/organizations/{org}/audit-events";
const WORKSPACES: &str = "/organizations/{org}/workspaces";
const PROJECTS: &str = "/organizations/{org}/workspaces/{ws}/projects";
const ENVIRONMENTS: &str = "/organizations/{org}/projects/{project}/environments";
const CONNECTIONS: &str = "/organizations/{org}/projects/{project}/environments/{env}/connections";
const CONNECTION: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/connections/{connection}";
const CONNECTION_DRAFT_TEST: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/connections/test";
const CONNECTION_STORED_TEST: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/connections/{connection}/test";

const ASSETS: &str = "/organizations/{org}/projects/{project}/environments/{env}/assets";
const ASSET: &str = "/organizations/{org}/projects/{project}/environments/{env}/assets/{asset}";
const DATA_POINTS: &str = "/organizations/{org}/projects/{project}/environments/{env}/data-points";
const DATA_POINT: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/data-points/{point}";
const DATA_POINT_READ: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/data-points/{point}/read";

const RUNTIMES: &str = "/organizations/{org}/projects/{project}/environments/{env}/runtimes";
const RUNTIME_REVOKE: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/runtimes/{runtime}/revoke";
const RUNTIME_READINGS: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/runtimes/{runtime}/readings";

const WORKFLOWS: &str = "/organizations/{org}/projects/{project}/workflows";
const WORKFLOW: &str = "/organizations/{org}/projects/{project}/workflows/{workflow}";
const RUN: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/workflows/{workflow}/run";
const VERSIONS: &str = "/organizations/{org}/projects/{project}/workflows/{workflow}/versions";
const DEPLOYMENTS: &str = "/organizations/{org}/projects/{project}/environments/{env}/deployments";
const DEPLOYMENT_APPROVE: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/deployments/{deployment}/approve";
const DEPLOYMENT_REJECT: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/deployments/{deployment}/reject";
const DEPLOYMENT_ROLLBACK_PATH: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/deployments/{deployment}/rollback";
const DELIVERIES: &str = "/organizations/{org}/projects/{project}/environments/{env}/deliveries";
const NOTIFICATION_TEST_PATH: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/notifications/test";
const EXECUTIONS: &str = "/organizations/{org}/projects/{project}/environments/{env}/executions";
const EXECUTION: &str =
    "/organizations/{org}/projects/{project}/environments/{env}/executions/{execution}";

/// The declaration of every endpoint. Adding one here is the only way to add one.
pub fn api(state: AppState) -> ApiRouter {
    use Access::{Member, Requires, SignedIn};
    use Verb::{Delete, Get, Patch, Post};

    let manage = Requires(ORGANIZATION_MANAGE);
    let view = Requires(CONNECTION_VIEW);
    let test = Requires(CONNECTION_TEST);

    ApiRouter::new(state)
        .endpoint(Get, "/me", SignedIn, me)
        .endpoint(Post, "/organizations", SignedIn, create_organization)
        .endpoint(Get, "/organizations/{org}", Member, get_organization)
        .endpoint(Get, CONNECTORS, Member, list_connectors)
        .endpoint(Get, MEMBERS, manage, members::list)
        .endpoint(Post, MEMBERS, manage, members::add)
        .endpoint(Post, MEMBER_STATUS, manage, members::set_status)
        .endpoint(Post, BINDINGS, manage, members::grant)
        .endpoint(Delete, BINDING, manage, members::revoke)
        .endpoint(Get, ROLES, manage, members::roles)
        .endpoint(Get, AUDIT, Requires(AUDIT_VIEW), audit::list)
        .endpoint(Get, WORKSPACES, Member, list_workspaces)
        .endpoint(
            Post,
            WORKSPACES,
            Requires(WORKSPACE_CREATE),
            create_workspace,
        )
        .endpoint(Get, PROJECTS, Member, list_projects)
        .endpoint(Post, PROJECTS, Requires(PROJECT_CREATE), create_project)
        .endpoint(Get, ENVIRONMENTS, Member, list_environments)
        .endpoint(
            Post,
            ENVIRONMENTS,
            Requires(PROJECT_MANAGE),
            create_environment,
        )
        .endpoint(Get, CONNECTIONS, view, connections::list)
        .endpoint(
            Post,
            CONNECTIONS,
            Requires(CONNECTION_CREATE),
            connections::create,
        )
        .endpoint(Post, CONNECTION_DRAFT_TEST, test, connections::test_draft)
        .endpoint(Get, CONNECTION, view, connections::get)
        .endpoint(
            Patch,
            CONNECTION,
            Requires(CONNECTION_UPDATE),
            connections::update,
        )
        .endpoint(Post, CONNECTION_STORED_TEST, test, connections::test_stored)
        .endpoint(Get, ASSETS, Requires(DEVICE_VIEW), devices::list_assets)
        .endpoint(Post, ASSETS, Requires(DEVICE_MANAGE), devices::create_asset)
        .endpoint(Patch, ASSET, Requires(DEVICE_MANAGE), devices::update_asset)
        .endpoint(
            Get,
            DATA_POINTS,
            Requires(DEVICE_VIEW),
            devices::list_points,
        )
        .endpoint(
            Post,
            DATA_POINTS,
            Requires(DEVICE_MANAGE),
            devices::create_point,
        )
        .endpoint(
            Patch,
            DATA_POINT,
            Requires(DEVICE_MANAGE),
            devices::update_point,
        )
        .endpoint(
            Post,
            DATA_POINT_READ,
            Requires(DEVICE_COMMAND_READ),
            devices::read_point,
        )
        .endpoint(Get, WORKFLOWS, Requires(WORKFLOW_VIEW), workflows::list)
        .endpoint(
            Post,
            WORKFLOWS,
            Requires(INTEGRATION_DESIGN),
            workflows::create,
        )
        .endpoint(Get, WORKFLOW, Requires(WORKFLOW_VIEW), workflows::get)
        .endpoint(
            Patch,
            WORKFLOW,
            Requires(INTEGRATION_DESIGN),
            workflows::update,
        )
        .endpoint(
            Get,
            VERSIONS,
            Requires(WORKFLOW_VIEW),
            deployments::versions,
        )
        .endpoint(
            Post,
            VERSIONS,
            Requires(INTEGRATION_DESIGN),
            deployments::create_version,
        )
        .endpoint(Get, DEPLOYMENTS, Requires(WORKFLOW_VIEW), deployments::list)
        // Production also needs `deployment.promote`, which the handler checks.
        .endpoint(
            Post,
            DEPLOYMENTS,
            Requires(DEPLOYMENT_CREATE),
            deployments::request,
        )
        .endpoint(
            Post,
            DEPLOYMENT_APPROVE,
            Requires(WORKFLOW_APPROVE),
            deployments::approve,
        )
        .endpoint(
            Post,
            DEPLOYMENT_REJECT,
            Requires(WORKFLOW_APPROVE),
            deployments::reject,
        )
        .endpoint(
            Post,
            DEPLOYMENT_ROLLBACK_PATH,
            Requires(DEPLOYMENT_ROLLBACK),
            deployments::rollback,
        )
        .endpoint(Get, RUNTIMES, Requires(RUNTIME_VIEW), runtimes::list)
        .endpoint(Post, RUNTIMES, Requires(RUNTIME_MANAGE), runtimes::create)
        .endpoint(
            Get,
            RUNTIME_READINGS,
            Requires(RUNTIME_VIEW),
            runtimes::readings,
        )
        .endpoint(
            Post,
            RUNTIME_REVOKE,
            Requires(RUNTIME_MANAGE),
            runtimes::revoke,
        )
        .endpoint(Post, RUN, Requires(WORKFLOW_EXECUTE), workflows::run)
        .endpoint(
            Get,
            EXECUTIONS,
            Requires(WORKFLOW_VIEW),
            workflows::list_executions,
        )
        .endpoint(
            Get,
            EXECUTION,
            Requires(WORKFLOW_VIEW),
            workflows::get_execution,
        )
        .endpoint(
            Get,
            DELIVERIES,
            Requires(NOTIFICATION_VIEW),
            notifications::list,
        )
        .endpoint(
            Post,
            NOTIFICATION_TEST_PATH,
            Requires(NOTIFICATION_TEST),
            notifications::test,
        )
        // Deletions come last: the generated tests call the routes in this order.
        .endpoint(
            Delete,
            DATA_POINT,
            Requires(DEVICE_MANAGE),
            devices::delete_point,
        )
        .endpoint(
            Delete,
            ASSET,
            Requires(DEVICE_MANAGE),
            devices::delete_asset,
        )
        // Its runs go with a workflow.
        .endpoint(
            Delete,
            WORKFLOW,
            Requires(INTEGRATION_DESIGN),
            workflows::delete,
        )
        // A connection that data points read through cannot be removed, so it goes after them.
        .endpoint(
            Delete,
            CONNECTION,
            Requires(CONNECTION_DELETE),
            connections::delete,
        )
}

pub fn routes(state: AppState) -> Router<AppState> {
    api(state).into_router()
}

#[derive(Deserialize)]
struct NewName {
    name: String,
}

#[derive(Deserialize)]
struct NewEnvironment {
    name: String,
    kind: String,
}

/// The connector catalogue: each manifest with the schemas a form is drawn from.
async fn list_connectors(State(state): State<AppState>) -> impl IntoResponse {
    let mut manifests: Vec<_> = state
        .connectors
        .iter()
        .map(|connector| connector.manifest().spec())
        .collect();
    manifests.sort_by(|a, b| a.id.cmp(&b.id));
    ok(json!(manifests))
}

/// The caller and the organizations it belongs to. This is how a client learns which
/// organization ids it may work in.
async fn me(State(state): State<AppState>, caller: Caller) -> Result<impl IntoResponse, ApiError> {
    let user = caller.user;
    let ctx = RlsContext::identity(user.subject.clone(), user.id.0);
    let mut tx = begin(&state.pool, &ctx).await?;
    let memberships: Vec<Value> = memberships::for_user(&mut tx, user.id)
        .await?
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id.public(),
                "organization_id": m.organization_id.public(),
                "status": m.status.as_str(),
            })
        })
        .collect();
    Ok(ok(json!({
        "user": { "id": user.id.public(), "display_name": user.display_name },
        "memberships": memberships,
    })))
}

/// Any signed-in user may start an organization and becomes its owner.
async fn create_organization(
    State(state): State<AppState>,
    caller: Caller,
    ApiJson(body): ApiJson<NewName>,
) -> Result<impl IntoResponse, ApiError> {
    let name = clean_name(&body.name, 200)?;
    let user = caller.user;
    // The id is chosen here, so row-level security lets exactly this organization be written.
    let organization = OrganizationId::new();
    let ctx = RlsContext::member(
        user.subject.clone(),
        user.id.0,
        TenantContext::from_authenticated(organization),
    );
    let mut tx = begin(&state.pool, &ctx).await?;
    organizations::create(
        &mut tx,
        organization,
        user.id,
        &name,
        Some(&current_request_id()),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ok(json!({ "id": organization.public(), "name": name })),
    ))
}

async fn get_organization(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let name = organizations::name(&mut tx, tenant.organization).await?;
    Ok(ok(
        json!({ "id": tenant.organization.public(), "name": name }),
    ))
}

async fn list_workspaces(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let tree = resources::tree(&mut tx, tenant.organization).await?;
    let visible = tenant.visible(&tree);
    let items: Vec<Value> = hierarchy::workspaces(&mut tx, tenant.organization)
        .await?
        .into_iter()
        .filter(|w| visible.contains(&w.id.0))
        .map(|w| json!({ "id": w.id.public(), "name": w.name }))
        .collect();
    Ok(ok(items))
}

/// The workspace named by the path; the access layer has already found it.
fn path_workspace(tenant: &Tenant) -> Result<WorkspaceId, ApiError> {
    Ok(tenant
        .resource
        .workspace
        .map(WorkspaceId)
        .ok_or(AppError::NotFound)?)
}

fn path_project(tenant: &Tenant) -> Result<ProjectId, ApiError> {
    Ok(tenant
        .resource
        .project
        .map(ProjectId)
        .ok_or(AppError::NotFound)?)
}

fn actor<'a>(caller: &Caller, request_id: &'a str) -> Actor<'a> {
    Actor {
        user: caller.user.id,
        request_id: Some(request_id),
    }
}

async fn create_workspace(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewName>,
) -> Result<impl IntoResponse, ApiError> {
    let name = clean_name(&body.name, 200)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = hierarchy::create_workspace(
        &mut tx,
        tenant.organization,
        &name,
        actor(&caller, &request_id),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ok(json!({ "id": id.public(), "name": name })),
    ))
}

async fn list_projects(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let workspace = path_workspace(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let tree = resources::tree(&mut tx, tenant.organization).await?;
    let visible = tenant.visible(&tree);
    let items: Vec<Value> = hierarchy::projects(&mut tx, tenant.organization, workspace)
        .await?
        .into_iter()
        .filter(|p| visible.contains(&p.id.0))
        .map(|p| {
            json!({ "id": p.id.public(), "workspace_id": p.workspace_id.public(), "name": p.name })
        })
        .collect();
    Ok(ok(items))
}

async fn create_project(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewName>,
) -> Result<impl IntoResponse, ApiError> {
    let name = clean_name(&body.name, 200)?;
    let workspace = path_workspace(&tenant)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = hierarchy::create_project(
        &mut tx,
        tenant.organization,
        workspace,
        &name,
        actor(&caller, &request_id),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ok(json!({ "id": id.public(), "workspace_id": workspace.public(), "name": name })),
    ))
}

async fn list_environments(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let project = path_project(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let tree = resources::tree(&mut tx, tenant.organization).await?;
    let visible = tenant.visible(&tree);
    let items: Vec<Value> = hierarchy::environments(&mut tx, tenant.organization, project)
        .await?
        .into_iter()
        .filter(|e| visible.contains(&e.id.0))
        .map(|e| environment_json(e.id.public(), project, &e.name, e.kind))
        .collect();
    Ok(ok(items))
}

fn environment_json(id: String, project: ProjectId, name: &str, kind: EnvironmentKind) -> Value {
    json!({
        "id": id,
        "project_id": project.public(),
        "name": name,
        "kind": hierarchy::kind_name(kind),
    })
}

async fn create_environment(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewEnvironment>,
) -> Result<impl IntoResponse, ApiError> {
    let name = clean_name(&body.name, 100)?;
    let kind = hierarchy::parse_kind(&body.kind).ok_or_else(|| {
        crate::input::invalid("kind", "expected development, staging or production")
    })?;
    let project = path_project(&tenant)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = hierarchy::create_environment(
        &mut tx,
        tenant.organization,
        project,
        &name,
        kind,
        actor(&caller, &request_id),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        ok(environment_json(id.public(), project, &name, kind)),
    ))
}
