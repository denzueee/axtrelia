//! Builds the [`ResourcePath`] that authorization needs from stored rows. A resource that does
//! not exist, or belongs to another organization, is simply not found.

use authz::ResourcePath;
use shared_kernel::{EnvironmentId, OrganizationId, ProjectId, WorkspaceId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{TenancyError, hierarchy};

pub fn organization(organization: OrganizationId) -> ResourcePath {
    ResourcePath::organization(organization.0)
}

pub async fn workspace(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workspace: WorkspaceId,
) -> Result<ResourcePath, TenancyError> {
    let id: Uuid =
        sqlx::query_scalar("SELECT id FROM workspaces WHERE id = $1 AND organization_id = $2")
            .bind(workspace.0)
            .bind(organization.0)
            .fetch_one(conn)
            .await?;
    Ok(ResourcePath {
        organization: organization.0,
        workspace: Some(id),
        project: None,
        environment: None,
    })
}

pub async fn project(
    conn: &mut PgConnection,
    organization: OrganizationId,
    project: ProjectId,
) -> Result<ResourcePath, TenancyError> {
    let (workspace_id, id): (Uuid, Uuid) = sqlx::query_as(
        "SELECT workspace_id, id FROM projects WHERE id = $1 AND organization_id = $2",
    )
    .bind(project.0)
    .bind(organization.0)
    .fetch_one(conn)
    .await?;
    Ok(ResourcePath {
        organization: organization.0,
        workspace: Some(workspace_id),
        project: Some(id),
        environment: None,
    })
}

pub async fn environment(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
) -> Result<ResourcePath, TenancyError> {
    let (workspace_id, project_id, id, kind): (Uuid, Uuid, Uuid, String) = sqlx::query_as(
        "SELECT p.workspace_id, e.project_id, e.id, e.kind
           FROM environments e
           JOIN projects p ON p.organization_id = e.organization_id AND p.id = e.project_id
          WHERE e.id = $1 AND e.organization_id = $2",
    )
    .bind(environment.0)
    .bind(organization.0)
    .fetch_one(conn)
    .await?;
    let kind = hierarchy::parse_kind(&kind).ok_or(TenancyError::NotFound)?;
    Ok(ResourcePath {
        organization: organization.0,
        workspace: Some(workspace_id),
        project: Some(project_id),
        environment: Some((id, kind)),
    })
}

/// Workspace id, project id, environment id and environment kind.
type Node = (Uuid, Option<Uuid>, Option<Uuid>, Option<String>);

/// The path of every node below the organization. Used to decide which nodes a user can see:
/// a grant on a project also makes its workspace listable.
pub async fn tree(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> Result<Vec<ResourcePath>, TenancyError> {
    let rows: Vec<Node> = sqlx::query_as(
        "SELECT w.id, NULL::uuid, NULL::uuid, NULL::text FROM workspaces w
          WHERE w.organization_id = $1
         UNION ALL
         SELECT p.workspace_id, p.id, NULL::uuid, NULL::text FROM projects p
          WHERE p.organization_id = $1
         UNION ALL
         SELECT p.workspace_id, p.id, e.id, e.kind FROM environments e
           JOIN projects p ON p.organization_id = e.organization_id AND p.id = e.project_id
          WHERE e.organization_id = $1",
    )
    .bind(organization.0)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(workspace, project, environment, kind)| ResourcePath {
            organization: organization.0,
            workspace: Some(workspace),
            project,
            environment: environment.zip(kind.as_deref().and_then(hierarchy::parse_kind)),
        })
        .collect())
}
