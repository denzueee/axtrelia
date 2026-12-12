/** Sends someone who names no project, or no environment, to one they may see. */
import { Navigate, useParams } from "react-router";

import { ErrorNotice, Loading } from "../components/ui.tsx";
import { dashboardPath } from "../lib/overview.ts";
import {
  defaultEnvironment,
  loadEnvironments,
  loadOrganizations,
  loadTree,
} from "../lib/tenant.ts";
import { useLoad } from "../lib/useLoad.ts";
import { useServices } from "../services.ts";

export function Enter() {
  const { api } = useServices();
  const { org, project } = useParams();
  const load = useLoad(`${org ?? ""}/${project ?? ""}`, async () => {
    const organization = org ?? (await loadOrganizations(api)).organizations[0]?.id;
    if (!organization) return "/welcome";
    const projects = (await loadTree(api, organization)).flatMap((node) => node.projects);
    const chosen = project ? projects.find((p) => p.id === project) : projects[0];
    const setup = `/welcome?organization=${organization}`;
    if (!chosen) return setup;
    const environment = defaultEnvironment(await loadEnvironments(api, organization, chosen.id));
    return environment ? dashboardPath(organization, chosen.id, environment.id) : setup;
  });

  if (load.error)
    return (
      <main className="alone">
        <ErrorNotice error={load.error} onRetry={load.reload} />
      </main>
    );
  return load.data ? <Navigate to={load.data} replace /> : <Loading label="Finding your project" />;
}
