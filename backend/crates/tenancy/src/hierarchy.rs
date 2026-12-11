//! Workspaces, projects and environments. References are checked by composite foreign keys
//! that include the organization, so a project can never point at another organization's
//! workspace, even through a bug.

use authz::EnvironmentKind;
use shared_kernel::{EnvironmentId, OrganizationId, ProjectId, WorkspaceId};
use sqlx::PgConnection;

use crate::TenancyError;

pub async fn create_workspace(
    conn: &mut PgConnection,
    organization: OrganizationId,
    name: &str,
) -> Result<WorkspaceId, TenancyError> {
    let id = WorkspaceId::new();
    sqlx::query("INSERT INTO workspaces (id, organization_id, name) VALUES ($1, $2, $3)")
        .bind(id.0)
        .bind(organization.0)
        .bind(name)
        .execute(conn)
        .await?;
    Ok(id)
}

pub async fn create_project(
    conn: &mut PgConnection,
    organization: OrganizationId,
    workspace: WorkspaceId,
    name: &str,
) -> Result<ProjectId, TenancyError> {
    let id = ProjectId::new();
    sqlx::query(
        "INSERT INTO projects (id, organization_id, workspace_id, name) VALUES ($1, $2, $3, $4)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(workspace.0)
    .bind(name)
    .execute(conn)
    .await?;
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
    .execute(conn)
    .await?;
    Ok(id)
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
