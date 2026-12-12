//! Versions of a workflow, and which of them runs in which environment.
//!
//! A version is a copy of the draft that is never changed. A deployment puts a version to work
//! in one environment; production asks a second person to approve it first. Every function
//! takes a transaction that already carries the tenant context. Who may do what is decided by
//! the caller; the rules about state are kept here, so they hold whoever calls.

use serde_json::{Value, json};
use shared_kernel::{
    DeploymentId, EnvironmentId, OrganizationId, ProjectId, UserId, VersionId, WorkflowId,
};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::store::{Actor, record};
use crate::{Definition, WorkflowError};

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub id: VersionId,
    pub workflow_id: WorkflowId,
    pub number: i32,
    pub definition: Definition,
    pub note: String,
    pub created_by: Option<UserId>,
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeploymentStatus {
    PendingApproval,
    Active,
    Superseded,
    Rejected,
    RolledBack,
}

impl DeploymentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PendingApproval => "pending_approval",
            Self::Active => "active",
            Self::Superseded => "superseded",
            Self::Rejected => "rejected",
            Self::RolledBack => "rolled_back",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "active" => Self::Active,
            "superseded" => Self::Superseded,
            "rejected" => Self::Rejected,
            "rolled_back" => Self::RolledBack,
            _ => Self::PendingApproval,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Deployment {
    pub id: DeploymentId,
    pub environment_id: EnvironmentId,
    pub workflow_id: WorkflowId,
    pub version_id: VersionId,
    pub version: i32,
    pub status: DeploymentStatus,
    pub requested_by: Option<UserId>,
    pub decided_by: Option<UserId>,
    pub note: String,
    pub rollback_of: Option<DeploymentId>,
    pub requested_at: OffsetDateTime,
    pub decided_at: Option<OffsetDateTime>,
}

/// Why a change of state was refused. `NotFound` and the database are [`WorkflowError`].
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ReleaseRefusal {
    /// The requester of a deployment may not approve it.
    #[error("the person who asked for a deployment cannot approve it")]
    SelfApproval,
    /// Not in the state the change needs: nothing is waiting, or nothing came before.
    #[error("{0}")]
    State(&'static str),
}

/// Either a refusal about state or an error of the store.
#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error(transparent)]
    Refused(#[from] ReleaseRefusal),
    #[error(transparent)]
    Workflow(#[from] WorkflowError),
}

impl From<sqlx::Error> for ReleaseError {
    fn from(error: sqlx::Error) -> Self {
        Self::Workflow(error.into())
    }
}

macro_rules! deployment_columns {
    () => {
        "d.id, d.environment_id, d.workflow_id, d.version_id, v.number, d.status,
         d.requested_by, d.decided_by, d.note, d.rollback_of, d.requested_at, d.decided_at"
    };
}

fn version_of(row: &PgRow) -> Result<Version, WorkflowError> {
    Ok(Version {
        id: VersionId(row.try_get("id")?),
        workflow_id: WorkflowId(row.try_get("workflow_id")?),
        number: row.try_get("number")?,
        definition: serde_json::from_value(row.try_get::<Value, _>("definition")?)
            .map_err(|e| WorkflowError::Database(sqlx::Error::Decode(Box::new(e))))?,
        note: row.try_get("note")?,
        created_by: row.try_get::<Option<Uuid>, _>("created_by")?.map(UserId),
        created_at: row.try_get("created_at")?,
    })
}

fn deployment_of(row: &PgRow) -> Result<Deployment, WorkflowError> {
    Ok(Deployment {
        id: DeploymentId(row.try_get("id")?),
        environment_id: EnvironmentId(row.try_get("environment_id")?),
        workflow_id: WorkflowId(row.try_get("workflow_id")?),
        version_id: VersionId(row.try_get("version_id")?),
        version: row.try_get("number")?,
        status: DeploymentStatus::parse(row.try_get::<&str, _>("status")?),
        requested_by: row.try_get::<Option<Uuid>, _>("requested_by")?.map(UserId),
        decided_by: row.try_get::<Option<Uuid>, _>("decided_by")?.map(UserId),
        note: row.try_get("note")?,
        rollback_of: row
            .try_get::<Option<Uuid>, _>("rollback_of")?
            .map(DeploymentId),
        requested_at: row.try_get("requested_at")?,
        decided_at: row.try_get("decided_at")?,
    })
}

/// Keeps the draft as the next version, exactly as it is.
pub async fn create_version(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    workflow: WorkflowId,
    note: &str,
    actor: Actor<'_>,
) -> Result<Version, WorkflowError> {
    // The row of the workflow is locked, so two versions made at once get two numbers.
    let draft: Value = sqlx::query_scalar(
        "SELECT definition FROM workflows
          WHERE organization_id = $1 AND project_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(organization.0)
    .bind(project.0)
    .bind(workflow.0)
    .fetch_one(&mut *conn)
    .await?;
    let id = VersionId::new();
    sqlx::query(
        "INSERT INTO workflow_versions
           (id, organization_id, workflow_id, number, definition, note, created_by)
         VALUES ($1, $2, $3,
                 (SELECT COALESCE(max(number), 0) + 1 FROM workflow_versions
                   WHERE organization_id = $2 AND workflow_id = $3),
                 $4, $5, $6)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(workflow.0)
    .bind(&draft)
    .bind(note)
    .bind(actor.user.map(|u| u.0))
    .execute(&mut *conn)
    .await?;
    let version = get_version(conn, organization, workflow, id).await?;
    record(
        conn,
        organization,
        actor,
        "workflow.version",
        "workflow",
        workflow.0,
        json!({ "version": version.number }),
    )
    .await?;
    Ok(version)
}

async fn get_version(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workflow: WorkflowId,
    id: VersionId,
) -> Result<Version, WorkflowError> {
    let row = sqlx::query(
        "SELECT id, workflow_id, number, definition, note, created_by, created_at
           FROM workflow_versions
          WHERE organization_id = $1 AND workflow_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(workflow.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    version_of(&row)
}

/// Newest first. The workflow must be in the project, or nothing is found.
pub async fn list_versions(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    workflow: WorkflowId,
) -> Result<Vec<Version>, WorkflowError> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflows WHERE organization_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(project.0)
    .bind(workflow.0)
    .fetch_optional(&mut *conn)
    .await?;
    found.ok_or(WorkflowError::NotFound)?;
    sqlx::query(
        "SELECT id, workflow_id, number, definition, note, created_by, created_at
           FROM workflow_versions
          WHERE organization_id = $1 AND workflow_id = $2 ORDER BY number DESC",
    )
    .bind(organization.0)
    .bind(workflow.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(version_of)
    .collect()
}

/// Whether the environment is production, which asks for approval. `NotFound` when it is not
/// in the project of the workflow.
async fn needs_approval(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    workflow: WorkflowId,
) -> Result<bool, WorkflowError> {
    let kind: String = sqlx::query_scalar(
        "SELECT e.kind FROM environments e
           JOIN workflows w ON w.organization_id = e.organization_id AND w.project_id = e.project_id
          WHERE e.organization_id = $1 AND e.id = $2 AND w.id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(workflow.0)
    .fetch_one(&mut *conn)
    .await?;
    Ok(kind == "production")
}

/// Takes the row of the workflow, so changes to what runs where are made one after the other:
/// two at once would each demote the active deployment and then both try to add one. Always
/// taken before any deployment row, so two of them cannot wait on each other.
async fn lock_workflow(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workflow: WorkflowId,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT id FROM workflows WHERE organization_id = $1 AND id = $2 FOR UPDATE")
        .bind(organization.0)
        .bind(workflow.0)
        .fetch_one(&mut *conn)
        .await?;
    Ok(())
}

/// The same lock, for a change that starts from one of its deployments.
async fn lock_workflow_of(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
) -> Result<(), sqlx::Error> {
    let workflow: Uuid = sqlx::query_scalar(
        "SELECT workflow_id FROM deployments
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    lock_workflow(conn, organization, WorkflowId(workflow)).await
}

/// Asks to put a version to work in an environment. Outside production it is active at once
/// and replaces the one that was; in production it waits for another person to approve it.
pub async fn request_deployment(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    workflow: WorkflowId,
    version: i32,
    note: &str,
    actor: Actor<'_>,
) -> Result<Deployment, ReleaseError> {
    lock_workflow(conn, organization, workflow).await?;
    let waits = needs_approval(conn, organization, environment, workflow).await?;
    let version_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_versions
          WHERE organization_id = $1 AND workflow_id = $2 AND number = $3",
    )
    .bind(organization.0)
    .bind(workflow.0)
    .bind(version)
    .fetch_one(&mut *conn)
    .await?;
    if waits {
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM deployments
              WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
                AND status = 'pending_approval')",
        )
        .bind(organization.0)
        .bind(environment.0)
        .bind(workflow.0)
        .fetch_one(&mut *conn)
        .await?;
        if pending {
            return Err(
                ReleaseRefusal::State("a deployment of this workflow is already waiting").into(),
            );
        }
    } else {
        // Outside production this takes effect now.
        sqlx::query(
            "UPDATE deployments SET status = 'superseded', decided_at = now()
              WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
                AND status = 'active'",
        )
        .bind(organization.0)
        .bind(environment.0)
        .bind(workflow.0)
        .execute(&mut *conn)
        .await?;
    }
    let id = DeploymentId::new();
    sqlx::query(
        "INSERT INTO deployments
           (id, organization_id, environment_id, workflow_id, version_id, status, requested_by,
            decided_by, note, decided_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, CASE WHEN $6 = 'active' THEN now() END)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(environment.0)
    .bind(workflow.0)
    .bind(version_id)
    .bind(if waits { "pending_approval" } else { "active" })
    .bind(actor.user.map(|u| u.0))
    .bind(if waits { None } else { actor.user.map(|u| u.0) })
    .bind(note)
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        if waits {
            "deployment.request"
        } else {
            "deployment.activate"
        },
        "deployment",
        id.0,
        json!({ "workflow_id": workflow.public(), "version": version,
                "environment_id": environment.public() }),
    )
    .await?;
    Ok(get_deployment(conn, organization, environment, id).await?)
}

pub async fn get_deployment(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
) -> Result<Deployment, WorkflowError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        deployment_columns!(),
        " FROM deployments d JOIN workflow_versions v
            ON v.organization_id = d.organization_id AND v.id = d.version_id
          WHERE d.organization_id = $1 AND d.environment_id = $2 AND d.id = $3"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    deployment_of(&row)
}

/// Newest first, of one workflow or of every workflow of the environment. `limit` counts the
/// newest; the live and the waiting ones are always there, however old, because what runs
/// cannot depend on how busy the history is.
pub async fn list_deployments(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    workflow: Option<WorkflowId>,
    limit: i64,
) -> Result<Vec<Deployment>, WorkflowError> {
    sqlx::query(concat!(
        "SELECT ",
        deployment_columns!(),
        " FROM deployments d JOIN workflow_versions v
            ON v.organization_id = d.organization_id AND v.id = d.version_id
          WHERE d.organization_id = $1 AND d.environment_id = $2
            AND ($3::uuid IS NULL OR d.workflow_id = $3)
            AND (d.status IN ('active', 'pending_approval') OR d.id IN (
                  SELECT n.id FROM deployments n
                   WHERE n.organization_id = $1 AND n.environment_id = $2
                     AND ($3::uuid IS NULL OR n.workflow_id = $3)
                   ORDER BY n.requested_at DESC, n.id DESC LIMIT $4))
          ORDER BY d.requested_at DESC, d.id DESC"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(workflow.map(|w| w.0))
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(deployment_of)
    .collect()
}

/// Locks the deployment, so two decisions about it are made one after the other.
async fn lock_pending(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
) -> Result<Deployment, ReleaseError> {
    lock_workflow_of(conn, organization, environment, id).await?;
    sqlx::query(
        "SELECT id FROM deployments
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let found = get_deployment(conn, organization, environment, id).await?;
    if found.status != DeploymentStatus::PendingApproval {
        return Err(ReleaseRefusal::State("this deployment is not waiting for approval").into());
    }
    Ok(found)
}

/// Approves a waiting deployment: it becomes the active one and replaces the one that was. The
/// approver must not be the person who asked.
pub async fn approve(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
    approver: UserId,
    actor: Actor<'_>,
) -> Result<Deployment, ReleaseError> {
    let waiting = lock_pending(conn, organization, environment, id).await?;
    if waiting.requested_by == Some(approver) {
        return Err(ReleaseRefusal::SelfApproval.into());
    }
    sqlx::query(
        "UPDATE deployments SET status = 'superseded', decided_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
            AND status = 'active'",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(waiting.workflow_id.0)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE deployments SET status = 'active', decided_by = $4, decided_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(approver.0)
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "deployment.approve",
        "deployment",
        id.0,
        json!({ "workflow_id": waiting.workflow_id.public(), "version": waiting.version }),
    )
    .await?;
    Ok(get_deployment(conn, organization, environment, id).await?)
}

/// Refuses a waiting deployment. Whoever may approve may refuse, the requester included, since
/// withdrawing a request harms nobody.
pub async fn reject(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
    decider: UserId,
    note: &str,
    actor: Actor<'_>,
) -> Result<Deployment, ReleaseError> {
    let waiting = lock_pending(conn, organization, environment, id).await?;
    sqlx::query(
        "UPDATE deployments SET status = 'rejected', decided_by = $4, decided_at = now(),
                note = CASE WHEN $5 = '' THEN note ELSE $5 END
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(decider.0)
    .bind(note)
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "deployment.reject",
        "deployment",
        id.0,
        json!({ "workflow_id": waiting.workflow_id.public(), "version": waiting.version }),
    )
    .await?;
    Ok(get_deployment(conn, organization, environment, id).await?)
}

/// Takes the active deployment out of service and puts the version it replaced back to work,
/// as a new deployment that names this one. History is only ever added to. A rollback needs no
/// approval: its purpose is to be quick.
pub async fn rollback(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DeploymentId,
    by: UserId,
    actor: Actor<'_>,
) -> Result<Deployment, ReleaseError> {
    lock_workflow_of(conn, organization, environment, id).await?;
    sqlx::query(
        "SELECT id FROM deployments
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let current = get_deployment(conn, organization, environment, id).await?;
    if current.status != DeploymentStatus::Active {
        return Err(ReleaseRefusal::State("only the active deployment can be rolled back").into());
    }
    // The version that was running before this one: the latest earlier deployment that was
    // replaced (not rolled back, which was bad), of another version. Ids are time ordered, and
    // unlike a timestamp they differ inside one transaction.
    let before: Option<Uuid> = sqlx::query_scalar(
        "SELECT version_id FROM deployments
          WHERE organization_id = $1 AND environment_id = $2 AND workflow_id = $3
            AND status = 'superseded' AND id < $4 AND version_id <> $5
          ORDER BY id DESC LIMIT 1",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(current.workflow_id.0)
    .bind(current.id.0)
    .bind(current.version_id.0)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(before) = before else {
        return Err(ReleaseRefusal::State("there is no earlier version to go back to").into());
    };
    sqlx::query(
        "UPDATE deployments SET status = 'rolled_back', decided_by = $4, decided_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(by.0)
    .execute(&mut *conn)
    .await?;
    let again = DeploymentId::new();
    sqlx::query(
        "INSERT INTO deployments
           (id, organization_id, environment_id, workflow_id, version_id, status, requested_by,
            decided_by, rollback_of, decided_at)
         VALUES ($1, $2, $3, $4, $5, 'active', $6, $6, $7, now())",
    )
    .bind(again.0)
    .bind(organization.0)
    .bind(environment.0)
    .bind(current.workflow_id.0)
    .bind(before)
    .bind(by.0)
    .bind(id.0)
    .execute(&mut *conn)
    .await?;
    let restored = get_deployment(conn, organization, environment, again).await?;
    record(
        conn,
        organization,
        actor,
        "deployment.rollback",
        "deployment",
        id.0,
        json!({ "workflow_id": current.workflow_id.public(), "from": current.version,
                "to": restored.version, "deployment_id": again.public() }),
    )
    .await?;
    Ok(restored)
}
