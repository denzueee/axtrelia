//! Workspaces, projects and environments. References are checked by composite foreign keys
//! that include the organization, so a project can never point at another organization's
//! workspace, even through a bug.

use audit::{AuditEvent, Outcome};
use authz::EnvironmentKind;
use shared_kernel::{EnvironmentId, OrganizationId, ProjectId, WorkspaceId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{Actor, TenancyError};

async fn audit_create(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    resource_type: &str,
    resource_id: Uuid,
) -> Result<(), TenancyError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: "user",
            actor_id: Some(actor.user.0),
            action,
            resource_type: Some(resource_type),
            resource_id: Some(resource_id),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: None,
        },
    )
    .await?;
    Ok(())
}

pub async fn create_workspace(
    conn: &mut PgConnection,
    organization: OrganizationId,
    name: &str,
    actor: Actor<'_>,
) -> Result<WorkspaceId, TenancyError> {
    let id = WorkspaceId::new();
    sqlx::query("INSERT INTO workspaces (id, organization_id, name) VALUES ($1, $2, $3)")
        .bind(id.0)
        .bind(organization.0)
        .bind(name)
        .execute(&mut *conn)
        .await?;
    audit_create(
        conn,
        organization,
        actor,
        "workspace.create",
        "workspace",
        id.0,
    )
    .await?;
    Ok(id)
}

pub async fn create_project(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workspace: WorkspaceId,
    name: &str,
    actor: Actor<'_>,
) -> Result<ProjectId, TenancyError> {
    let id = ProjectId::new();
    sqlx::query(
        "INSERT INTO projects (id, organization_id, workspace_id, name) VALUES ($1, $2, $3, $4)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(workspace.0)
    .bind(name)
    .execute(&mut *conn)
    .await?;
    audit_create(conn, organization, actor, "project.create", "project", id.0).await?;
    Ok(id)
}

pub fn kind_name(kind: EnvironmentKind) -> &'static str {
    match kind {
        EnvironmentKind::Development => "development",
        EnvironmentKind::Staging => "staging",
        EnvironmentKind::Production => "production",
    }
}

pub fn parse_kind(value: &str) -> Option<EnvironmentKind> {
    match value {
        "development" => Some(EnvironmentKind::Development),
        "staging" => Some(EnvironmentKind::Staging),
        "production" => Some(EnvironmentKind::Production),
        _ => None,
    }
}

pub async fn create_environment(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
    name: &str,
    kind: EnvironmentKind,
    actor: Actor<'_>,
) -> Result<EnvironmentId, TenancyError> {
    let id = EnvironmentId::new();
    sqlx::query(
        "INSERT INTO environments (id, organization_id, project_id, name, kind) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(project.0)
    .bind(name)
    .bind(kind_name(kind))
    .execute(&mut *conn)
    .await?;
    audit_create(
        conn,
        organization,
        actor,
        "environment.create",
        "environment",
        id.0,
    )
    .await?;
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: ProjectId,
    pub workspace_id: WorkspaceId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub id: EnvironmentId,
    pub project_id: ProjectId,
    pub name: String,
    pub kind: EnvironmentKind,
}

/// Every workspace of the organization. The caller filters by what the user may see.
pub async fn workspaces(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> Result<Vec<Workspace>, TenancyError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM workspaces WHERE organization_id = $1 ORDER BY name, id",
    )
    .bind(organization.0)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| Workspace {
            id: WorkspaceId(id),
            name,
        })
        .collect())
}

pub async fn projects(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workspace: WorkspaceId,
) -> Result<Vec<Project>, TenancyError> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM projects
          WHERE organization_id = $1 AND workspace_id = $2 ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(workspace.0)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name)| Project {
            id: ProjectId(id),
            workspace_id: workspace,
            name,
        })
        .collect())
}

pub async fn environments(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
) -> Result<Vec<Environment>, TenancyError> {
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, name, kind FROM environments
          WHERE organization_id = $1 AND project_id = $2 ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(project.0)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, name, kind)| {
            Some(Environment {
                id: EnvironmentId(id),
                project_id: project,
                name,
                kind: parse_kind(&kind)?,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environment_kinds_round_trip() {
        for kind in [
            EnvironmentKind::Development,
            EnvironmentKind::Staging,
            EnvironmentKind::Production,
        ] {
            assert_eq!(parse_kind(kind_name(kind)), Some(kind));
        }
        assert_eq!(parse_kind("qa"), None);
    }
}
