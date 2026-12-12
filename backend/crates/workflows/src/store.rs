//! Persistence of workflows, executions and steps. Every function takes a transaction that
//! already carries the tenant context.

use audit::{AuditEvent, Outcome};
use serde_json::{Value, json};
use shared_kernel::{EnvironmentId, ExecutionId, OrganizationId, ProjectId, UserId, WorkflowId};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Definition, WorkflowError};

/// Who performs a change, for the audit trail. A run started by a trigger has no user.
#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    pub user: Option<UserId>,
    pub request_id: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workflow {
    pub id: WorkflowId,
    pub project_id: ProjectId,
    pub name: String,
    pub description: String,
    pub definition: Definition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Succeeded,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Succeeded => "succeeded",
            Status::Failed => "failed",
        }
    }

    fn parse(text: &str) -> Status {
        match text {
            "succeeded" => Status::Succeeded,
            "failed" => Status::Failed,
            _ => Status::Running,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub class: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Execution {
    pub id: ExecutionId,
    pub environment_id: EnvironmentId,
    pub workflow_id: WorkflowId,
    pub status: Status,
    pub input: Value,
    pub idempotency_key: Option<String>,
    pub failure: Option<Failure>,
    pub started_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    /// The deployed version this run used; empty for a run of the draft.
    pub version: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub node_id: String,
    pub status: Status,
    pub attempt: i32,
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub failure: Option<Failure>,
    pub started_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
}

pub struct NewExecution<'a> {
    pub environment: EnvironmentId,
    pub workflow: WorkflowId,
    pub input: &'a Value,
    pub idempotency_key: Option<&'a str>,
}

/// Whether a run was already accepted under the delivery key of this start.
async fn key_taken(
    conn: &mut PgConnection,
    organization: OrganizationId,
    new: &NewExecution<'_>,
) -> Result<bool, WorkflowError> {
    let Some(key) = new.idempotency_key else {
        return Ok(false);
    };
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM executions
          WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
            AND idempotency_key = $4)",
    )
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.workflow.0)
    .bind(key)
    .fetch_one(&mut *conn)
    .await?)
}

pub(crate) async fn record(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    resource: &str,
    id: Uuid,
    detail: Value,
) -> Result<(), WorkflowError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: if actor.user.is_some() {
                "user"
            } else {
                "system"
            },
            actor_id: actor.user.map(|u| u.0),
            action,
            resource_type: Some(resource),
            resource_id: Some(id),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: Some(detail),
        },
    )
    .await?;
    Ok(())
}

fn checked(definition: &Definition) -> Result<Value, WorkflowError> {
    let problems = definition.problems();
    if !problems.is_empty() {
        return Err(WorkflowError::Invalid(problems));
    }
    serde_json::to_value(definition)
        .map_err(|e| WorkflowError::Database(sqlx::Error::Decode(Box::new(e))))
}

fn decode_definition(value: Value) -> Result<Definition, WorkflowError> {
    serde_json::from_value(value)
        .map_err(|e| WorkflowError::Database(sqlx::Error::Decode(Box::new(e))))
}

fn workflow_of(row: &PgRow) -> Result<Workflow, WorkflowError> {
    Ok(Workflow {
        id: WorkflowId(row.try_get("id")?),
        project_id: ProjectId(row.try_get("project_id")?),
        name: row.try_get("name")?,
        description: row.try_get("description")?,
        definition: decode_definition(row.try_get("definition")?)?,
    })
}

pub async fn create_workflow(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    name: &str,
    description: &str,
    definition: &Definition,
    actor: Actor<'_>,
) -> Result<WorkflowId, WorkflowError> {
    let stored = checked(definition)?;
    let id = WorkflowId::new();
    sqlx::query(
        "INSERT INTO workflows (id, organization_id, project_id, name, description, definition)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(project.0)
    .bind(name)
    .bind(description)
    .bind(&stored)
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "workflow.create",
        "workflow",
        id.0,
        json!({ "name": name }),
    )
    .await?;
    Ok(id)
}

pub async fn list_workflows(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
) -> Result<Vec<Workflow>, WorkflowError> {
    sqlx::query(
        "SELECT id, project_id, name, description, definition FROM workflows
          WHERE organization_id = $1 AND project_id = $2 ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(project.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(workflow_of)
    .collect()
}

pub async fn get_workflow(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    id: WorkflowId,
) -> Result<Workflow, WorkflowError> {
    let row = sqlx::query(
        "SELECT id, project_id, name, description, definition FROM workflows
          WHERE organization_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(project.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    workflow_of(&row)
}

/// An absent field keeps what is stored.
#[derive(Debug, Clone, Copy, Default)]
pub struct WorkflowChange<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub definition: Option<&'a Definition>,
}

/// A changed definition does not touch runs that began with the old one.
pub async fn update_workflow(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    id: WorkflowId,
    change: WorkflowChange<'_>,
    actor: Actor<'_>,
) -> Result<(), WorkflowError> {
    let WorkflowChange {
        name,
        description,
        definition,
    } = change;
    let stored = definition.map(checked).transpose()?;
    let changed = sqlx::query(
        "UPDATE workflows SET name = COALESCE($4, name), description = COALESCE($5, description),
                definition = COALESCE($6, definition), updated_at = now()
          WHERE organization_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(project.0)
    .bind(id.0)
    .bind(name)
    .bind(description)
    .bind(stored.as_ref())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(WorkflowError::NotFound);
    }
    record(
        conn,
        organization,
        actor,
        "workflow.update",
        "workflow",
        id.0,
        json!({ "name": name, "definition_changed": definition.is_some() }),
    )
    .await
}

/// Removing a workflow removes its runs with it.
pub async fn delete_workflow(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    id: WorkflowId,
    actor: Actor<'_>,
) -> Result<(), WorkflowError> {
    let removed = sqlx::query(
        "DELETE FROM workflows WHERE organization_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(project.0)
    .bind(id.0)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if removed == 0 {
        return Err(WorkflowError::NotFound);
    }
    record(
        conn,
        organization,
        actor,
        "workflow.delete",
        "workflow",
        id.0,
        json!({}),
    )
    .await
}

fn execution_of(row: &PgRow) -> Result<Execution, WorkflowError> {
    let class: Option<String> = row.try_get("error_class")?;
    let message: Option<String> = row.try_get("error_message")?;
    Ok(Execution {
        id: ExecutionId(row.try_get("id")?),
        environment_id: EnvironmentId(row.try_get("environment_id")?),
        workflow_id: WorkflowId(row.try_get("workflow_id")?),
        status: Status::parse(row.try_get::<&str, _>("status")?),
        input: row.try_get("input")?,
        idempotency_key: row.try_get("idempotency_key")?,
        failure: class.map(|class| Failure {
            class,
            message: message.unwrap_or_default(),
        }),
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
        version: row.try_get("version_number")?,
    })
}

/// Starts a run, or finds the one the same key started before. The boolean says whether this
/// call created it: only then does the caller run it.
pub async fn start_execution(
    conn: &mut PgConnection,
    organization: OrganizationId,
    new: &NewExecution<'_>,
    actor: Actor<'_>,
) -> Result<(Execution, bool), WorkflowError> {
    // The workflow must belong to the project of the environment it runs in.
    let (kind, draft): (String, Value) = sqlx::query_as(
        "SELECT e.kind, w.definition FROM workflows w
           JOIN environments e ON e.organization_id = w.organization_id
                              AND e.project_id = w.project_id
          WHERE w.organization_id = $1 AND w.id = $2 AND e.id = $3",
    )
    .bind(organization.0)
    .bind(new.workflow.0)
    .bind(new.environment.0)
    .fetch_one(&mut *conn)
    .await?;
    // A run uses the version that is deployed in its environment. Where none is, production
    // refuses to run and the other environments run the draft, so a workflow can be tried
    // before it is ever deployed.
    let deployed: Option<(Value, i32)> = sqlx::query_as(
        "SELECT v.definition, v.number FROM deployments d
           JOIN workflow_versions v ON v.organization_id = d.organization_id AND v.id = d.version_id
          WHERE d.organization_id = $1 AND d.environment_id = $2 AND d.workflow_id = $3
            AND d.status = 'active'",
    )
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.workflow.0)
    .fetch_optional(&mut *conn)
    .await?;
    let (definition, version) = match deployed {
        Some((definition, number)) => (definition, Some(number)),
        None if kind == "production" => {
            // A retry of a run that was accepted is that run, whatever happened to the
            // deployment since; only a new start is refused.
            if !key_taken(conn, organization, new).await? {
                return Err(WorkflowError::NotDeployed);
            }
            (draft, None)
        }
        None => (draft, None),
    };
    let id = ExecutionId::new();
    let created = sqlx::query(
        "INSERT INTO executions
           (id, organization_id, environment_id, workflow_id, definition, input, status,
            idempotency_key, version_number)
         VALUES ($1, $2, $3, $4, $5, $6, 'running', $7, $8)
         ON CONFLICT (organization_id, environment_id, workflow_id, idempotency_key)
           WHERE idempotency_key IS NOT NULL DO NOTHING",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.workflow.0)
    .bind(&definition)
    .bind(new.input)
    .bind(new.idempotency_key)
    .bind(version)
    .execute(&mut *conn)
    .await?
    .rows_affected()
        == 1;
    if created {
        record(
            conn,
            organization,
            actor,
            "execution.start",
            "execution",
            id.0,
            json!({ "workflow_id": new.workflow.public() }),
        )
        .await?;
        let execution = get_execution(conn, organization, new.environment, id).await?;
        return Ok((execution, true));
    }
    let row = sqlx::query(concat!(
        "SELECT ",
        execution_columns!(),
        " FROM executions
          WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
            AND idempotency_key = $4"
    ))
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.workflow.0)
    .bind(new.idempotency_key)
    .fetch_one(&mut *conn)
    .await?;
    Ok((execution_of(&row)?, false))
}

pub async fn get_execution(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ExecutionId,
) -> Result<Execution, WorkflowError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        execution_columns!(),
        " FROM executions
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    execution_of(&row)
}

/// Newest first, optionally of one workflow.
pub async fn list_executions(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    workflow: Option<WorkflowId>,
    limit: i64,
) -> Result<Vec<Execution>, WorkflowError> {
    sqlx::query(concat!(
        "SELECT ",
        execution_columns!(),
        " FROM executions
          WHERE organization_id = $1 AND environment_id = $2
            AND ($3::uuid IS NULL OR workflow_id = $3)
          ORDER BY started_at DESC, id DESC LIMIT $4"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(workflow.map(|w| w.0))
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(execution_of)
    .collect()
}

pub(crate) fn step_of(row: &PgRow) -> Result<Step, WorkflowError> {
    let class: Option<String> = row.try_get("error_class")?;
    let message: Option<String> = row.try_get("error_message")?;
    Ok(Step {
        node_id: row.try_get("node_id")?,
        status: Status::parse(row.try_get::<&str, _>("status")?),
        attempt: row.try_get("attempt")?,
        input: row.try_get("input")?,
        output: row.try_get("output")?,
        failure: class.map(|class| Failure {
            class,
            message: message.unwrap_or_default(),
        }),
        started_at: row.try_get("started_at")?,
        finished_at: row.try_get("finished_at")?,
    })
}

/// In the order the nodes started.
pub async fn list_steps(
    conn: &mut PgConnection,
    organization: OrganizationId,
    execution: ExecutionId,
) -> Result<Vec<Step>, WorkflowError> {
    sqlx::query(concat!(
        "SELECT ",
        step_columns!(),
        " FROM execution_steps
          WHERE organization_id = $1 AND execution_id = $2 ORDER BY started_at, node_id"
    ))
    .bind(organization.0)
    .bind(execution.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(step_of)
    .collect()
}
