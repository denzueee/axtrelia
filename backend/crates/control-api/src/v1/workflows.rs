//! Workflows of a project, and their runs in an environment.
//!
//! A workflow is saved only if it can run. A run is started here and driven in the background;
//! reading it shows each step as it is recorded.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, ErrorDetail, ExecutionId, ProjectId, TenantContext, WorkflowId};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use workflows::{
    Actor, Definition, Execution, NewExecution, Step, Workflow, WorkflowChange, WorkflowError,
};

use super::connections::environment;
use crate::access::Tenant;
use crate::caller::Caller;
use crate::error::{ApiError, REQUEST_ID, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, clean_name, invalid};

/// What starts a run is kept with it, so it is bounded.
const MAX_INPUT: usize = 16 * 1024;

#[derive(Deserialize)]
pub struct NewWorkflow {
    name: String,
    description: Option<String>,
    definition: Value,
}

/// An absent field keeps what is stored.
#[derive(Deserialize)]
pub struct WorkflowPatch {
    name: Option<String>,
    description: Option<String>,
    definition: Option<Value>,
}

#[derive(Deserialize, Default)]
pub struct RunBody {
    #[serde(default)]
    input: Option<Value>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

#[derive(Deserialize)]
pub struct Filter {
    workflow: Option<String>,
    limit: Option<i64>,
}

fn project(tenant: &Tenant) -> Result<ProjectId, ApiError> {
    Ok(tenant
        .resource
        .project
        .map(ProjectId)
        .ok_or(AppError::NotFound)?)
}

fn workflow_id(params: &HashMap<String, String>) -> Result<WorkflowId, ApiError> {
    Ok(params
        .get("workflow")
        .and_then(|v| WorkflowId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

fn execution_id(params: &HashMap<String, String>) -> Result<ExecutionId, ApiError> {
    Ok(params
        .get("execution")
        .and_then(|v| ExecutionId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

fn stamp(at: OffsetDateTime) -> Option<String> {
    at.format(&Rfc3339).ok()
}

fn workflow_json(workflow: &Workflow) -> Value {
    json!({
        "id": workflow.id.public(),
        "project_id": workflow.project_id.public(),
        "name": workflow.name,
        "description": workflow.description,
        "definition": workflow.definition,
    })
}

fn failure_json(failure: &Option<workflows::Failure>) -> Value {
    failure.as_ref().map_or(
        Value::Null,
        |f| json!({ "class": f.class, "message": f.message }),
    )
}

fn execution_json(execution: &Execution) -> Value {
    json!({
        "id": execution.id.public(),
        "environment_id": execution.environment_id.public(),
        "workflow_id": execution.workflow_id.public(),
        "status": execution.status.as_str(),
        "input": execution.input,
        "idempotency_key": execution.idempotency_key,
        "version": execution.version,
        "error": failure_json(&execution.failure),
        "started_at": stamp(execution.started_at),
        "finished_at": execution.finished_at.and_then(stamp),
    })
}

fn step_json(step: &Step) -> Value {
    json!({
        "node": step.node_id,
        "status": step.status.as_str(),
        "attempt": step.attempt,
        "input": step.input,
        "output": step.output,
        "error": failure_json(&step.failure),
        "started_at": stamp(step.started_at),
        "finished_at": step.finished_at.and_then(stamp),
    })
}

/// The definition as the person wrote it, read and checked. Every reason it cannot run is
/// reported, each against the place in the definition it concerns.
fn definition(value: Value) -> Result<Definition, ApiError> {
    serde_json::from_value(value).map_err(|e| invalid("definition", &format!("malformed: {e}")))
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = workflows::list_workflows(&mut tx, tenant.organization, project).await?;
    Ok(ok(all.iter().map(workflow_json).collect::<Vec<_>>()))
}

pub async fn get(
    State(state): State<AppState>,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let id = workflow_id(&params)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let found = workflows::get_workflow(&mut tx, tenant.organization, project, id).await?;
    Ok(ok(workflow_json(&found)))
}

fn description(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(text) = value else { return Ok(None) };
    let text = text.trim();
    if text.chars().count() > 500 {
        return Err(invalid("description", "too_long"));
    }
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(invalid("description", "has_control_characters"));
    }
    Ok(Some(text.to_string()))
}

pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewWorkflow>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let name = clean_name(&body.name, 100)?;
    let text = description(body.description.as_deref())?.unwrap_or_default();
    let definition = definition(body.definition)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = workflows::create_workflow(
        &mut tx,
        tenant.organization,
        project,
        &name,
        &text,
        &definition,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    let created = workflows::get_workflow(&mut tx, tenant.organization, project, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ok(workflow_json(&created))))
}

pub async fn update(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<WorkflowPatch>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let id = workflow_id(&params)?;
    let name = body
        .name
        .as_deref()
        .map(|n| clean_name(n, 100))
        .transpose()?;
    let text = description(body.description.as_deref())?;
    let changed = body.definition.map(definition).transpose()?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    workflows::update_workflow(
        &mut tx,
        tenant.organization,
        project,
        id,
        WorkflowChange {
            name: name.as_deref(),
            description: text.as_deref(),
            definition: changed.as_ref(),
        },
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    let found = workflows::get_workflow(&mut tx, tenant.organization, project, id).await?;
    tx.commit().await?;
    Ok(ok(workflow_json(&found)))
}

pub async fn delete(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let id = workflow_id(&params)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    workflows::delete_workflow(
        &mut tx,
        tenant.organization,
        project,
        id,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Starts a run and returns at once; the run goes on in the background. The same
/// `idempotency_key` starts the same run once, however often it is sent.
pub async fn run(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<RunBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let workflow = workflow_id(&params)?;
    let input = body.input.unwrap_or_else(|| json!({}));
    if !input.is_object() {
        return Err(invalid("input", "must_be_an_object"));
    }
    if input.to_string().len() > MAX_INPUT {
        return Err(invalid("input", "too_large"));
    }
    let key = body.idempotency_key.as_deref().map(str::trim);
    if let Some(key) = key
        && (key.is_empty() || key.chars().count() > 200 || key.chars().any(char::is_control))
    {
        return Err(invalid(
            "idempotency_key",
            "must_be_1_to_200_plain_characters",
        ));
    }

    let engine = state.engine();
    let request_id = current_request_id();
    let context = TenantContext::from_authenticated(tenant.organization);
    let (execution, created) = engine
        .start(
            context,
            &NewExecution {
                environment,
                workflow,
                input: &input,
                idempotency_key: key,
            },
            Actor {
                user: Some(caller.user.id),
                request_id: Some(&request_id),
            },
        )
        .await?;
    if created {
        let id = execution.id;
        tokio::spawn(REQUEST_ID.scope(request_id, async move {
            if let Err(error) = engine.run(context, id).await {
                // The run stays `running`; a worker that finds its lease expired takes it up.
                tracing::warn!(execution = %id.public(), %error, "a run stopped early");
            }
        }));
    }
    let status = if created {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        ok(json!({ "execution": execution_json(&execution), "created": created })),
    ))
}

pub async fn list_executions(
    State(state): State<AppState>,
    tenant: Tenant,
    Query(filter): Query<Filter>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let workflow = filter
        .workflow
        .as_deref()
        .map(|w| WorkflowId::from_public(w).ok_or_else(|| invalid("workflow", "not_a_workflow_id")))
        .transpose()?;
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all =
        workflows::list_executions(&mut tx, tenant.organization, environment, workflow, limit)
            .await?;
    Ok(ok(all.iter().map(execution_json).collect::<Vec<_>>()))
}

pub async fn get_execution(
    State(state): State<AppState>,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = execution_id(&params)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let execution = workflows::get_execution(&mut tx, tenant.organization, environment, id).await?;
    let steps = workflows::list_steps(&mut tx, tenant.organization, id).await?;
    let mut body = execution_json(&execution);
    body["steps"] = Value::Array(steps.iter().map(step_json).collect());
    Ok(ok(body))
}

/// The refusals of a definition, one per place, in the shape of every other validation error.
pub fn invalid_definition(problems: Vec<workflows::Problem>) -> AppError {
    AppError::Validation(
        problems
            .into_iter()
            .map(|p| ErrorDetail {
                field: Some(format!("definition{}", p.at)),
                issue: p.issue.to_string(),
            })
            .collect(),
    )
}

impl From<WorkflowError> for ApiError {
    fn from(error: WorkflowError) -> Self {
        Self(match error {
            WorkflowError::NotFound => AppError::NotFound,
            WorkflowError::NotDeployed => {
                AppError::Conflict("This workflow is not deployed to this environment.".into())
            }
            WorkflowError::Conflict => AppError::Conflict("the name is already used".into()),
            WorkflowError::Invalid(problems) => invalid_definition(problems),
            WorkflowError::LostLease => AppError::Internal(Box::new(WorkflowError::LostLease)),
            WorkflowError::Database(e) => crate::error::database_error(e),
        })
    }
}
