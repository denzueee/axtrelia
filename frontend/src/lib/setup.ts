/**
 * The first organization, workspace, project and environments. Each step keeps what already
 * exists, so a setup that failed half way can simply be run again.
 */
import type { Api } from "./api.ts";
import {
  type Environment,
  type Project,
  type Workspace,
  defaultEnvironment,
  loadEnvironments,
} from "./tenant.ts";

export interface SetupInput {
  organizationId?: string;
  organization: string;
  workspace: string;
  project: string;
}

const ENVIRONMENTS = [
  { name: "Staging", kind: "staging" },
  { name: "Production", kind: "production" },
] as const;

export async function setUp(
  api: Api,
  input: SetupInput,
  onOrganization: (id: string) => void = () => {},
) {
  let organization = input.organizationId;
  if (!organization) {
    const created = await api.post<{ id: string }>("/organizations", {
      name: input.organization.trim(),
    });
    organization = created.id;
    onOrganization(organization);
  }

  const workspaces = `/organizations/${organization}/workspaces`;
  const workspaceName = input.workspace.trim();
  const workspace =
    (await api.get<Workspace[]>(workspaces)).find((w) => w.name === workspaceName) ??
    (await api.post<Workspace>(workspaces, { name: workspaceName }));

  const projects = `${workspaces}/${workspace.id}/projects`;
  const projectName = input.project.trim();
  const project =
    (await api.get<Project[]>(projects)).find((p) => p.name === projectName) ??
    (await api.post<Project>(projects, { name: projectName }));

  const environments = await loadEnvironments(api, organization, project.id);
  for (const wanted of ENVIRONMENTS) {
    if (environments.some((e) => e.kind === wanted.kind)) continue;
    environments.push(
      await api.post<Environment>(
        `/organizations/${organization}/projects/${project.id}/environments`,
        wanted,
      ),
    );
  }
  const environment = defaultEnvironment(environments);
  if (!environment) throw new Error("the project has no environment");
  return { organization, project: project.id, environment: environment.id };
}
