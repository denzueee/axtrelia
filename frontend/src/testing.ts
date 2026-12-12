/** A stand-in for the control API, for tests: it keeps what is created and records each call. */
import { type Api, ApiError } from "./lib/api.ts";
import type { Connection, Manifest, TestResult } from "./lib/connections.ts";
import type { Asset, DataPoint, Reading } from "./lib/devices.ts";
import type { Deployment, Version } from "./lib/deployments.ts";
import type { AuditEntry, Binding, Member, Role } from "./lib/govern.ts";
import type { Runtime, StoredReading } from "./lib/runtimes.ts";
import type { Delivery } from "./lib/notifications.ts";
import { type ExecutionDetail, type Workflow, outline } from "./lib/workflows.ts";
import type { Environment, Organization, Project, Workspace } from "./lib/tenant.ts";

// The real manifest, so the form is tested against what the server sends.
import modbusManifest from "../../backend/crates/connectors/modbus-tcp/manifest.json";
import discordManifest from "../../backend/crates/connectors/discord/manifest.json";
import restManifest from "../../backend/crates/connectors/rest/manifest.json";

export const rest = restManifest as unknown as Manifest;
export const modbus = modbusManifest as unknown as Manifest;
export const discord = discordManifest as unknown as Manifest;

export interface FakeData {
  organizations: Organization[];
  workspaces: (Workspace & { organization: string })[];
  projects: Project[];
  environments: Environment[];
  connections: (Connection & { environment: string })[];
  manifests: Manifest[];
  assets: Asset[];
  dataPoints: DataPoint[];
  workflows: (Workflow & { project: string })[];
  executions: (ExecutionDetail & { environment: string })[];
  deliveries: (Delivery & { environment: string })[];
  versions: (Version & { project: string })[];
  deployments: Deployment[];
  runtimes: Runtime[];
  members: (Member & { organization: string })[];
  /** The audit trail, newest first. */
  audit: AuditEntry[];
  /** What runtimes sent, newest first. */
  runtimeReadings: (StoredReading & { runtime_id: string })[];
}

export interface Call {
  method: string;
  path: string;
  body?: unknown;
}

/** The roles the server lists, with a few of their permissions. */
export const ROLES: Role[] = [
  {
    name: "organization_owner",
    permissions: [{ permission: "organization.manage", restricted: false }],
  },
  {
    name: "integration_developer",
    permissions: [
      { permission: "integration.design", restricted: false },
      { permission: "deployment.create", restricted: true },
    ],
  },
  { name: "viewer", permissions: [{ permission: "workflow.view", restricted: false }] },
];

export function seeded(): Partial<FakeData> {
  return {
    organizations: [{ id: "org_1", name: "Demo Industries" }],
    workspaces: [{ id: "wsp_1", name: "Plant North", organization: "org_1" }],
    projects: [{ id: "prj_1", workspace_id: "wsp_1", name: "Cooling loop" }],
    environments: [
      { id: "env_1", project_id: "prj_1", name: "Staging", kind: "staging" },
      { id: "env_2", project_id: "prj_1", name: "Production", kind: "production" },
    ],
  };
}

export function fakeApi(initial: Partial<FakeData> = {}) {
  const data: FakeData = {
    organizations: [],
    workspaces: [],
    projects: [],
    environments: [],
    connections: [],
    assets: [],
    dataPoints: [],
    workflows: [],
    executions: [],
    deliveries: [],
    versions: [],
    deployments: [],
    runtimes: [],
    members: [],
    audit: [],
    runtimeReadings: [],
    ...structuredClone(initial),
    manifests: initial.manifests ?? [rest],
  };
  const calls: Call[] = [];
  const failures: { method: string; suffix: string; error: ApiError }[] = [];
  let testResult: TestResult = {
    ok: true,
    error_class: null,
    message: null,
    retryable: null,
    status: null,
    latency_ms: 12,
    checked_at: "2026-01-01T00:00:00Z",
  };

  let reading: Reading = {
    ok: true,
    value: 42,
    output: { values: [42] },
    output_omitted: false,
    latency_ms: 7,
    read_at: "2026-01-01T00:00:00Z",
  };

  /** Who the next requests come from; the person using the screen is usr_1. */
  let requester = "usr_1";
  let outcome: "running" | "succeeded" | "failed" = "succeeded";
  /** What a provider says to the next test message: null when it takes it. */
  let refusal: { class: string; message: string } | null = null;

  /** The record of messages, and a test message sent through a channel. */
  function notificationsOf(
    environment: string,
    method: string,
    parts: string[],
    input: Record<string, unknown>,
  ) {
    if (parts[0] === "deliveries") {
      return data.deliveries.filter((d) => d.environment === environment);
    }
    // notifications/test
    if (method !== "POST") throw notFound();
    const channel = data.connections.find((c) => c.id === input.channel) ?? fail();
    const delivery = {
      id: `dlv_${data.deliveries.length + 1}`,
      environment,
      connection_id: channel.id,
      execution_id: null,
      node: null,
      kind: "test" as const,
      text: String(input.text ?? "Test message from AXTRELIA."),
      state: refusal ? ("failed" as const) : ("sent" as const),
      attempt: 1,
      message_id: refusal ? null : "m_1",
      error: refusal,
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:01Z",
    };
    data.deliveries.unshift(delivery);
    return delivery;
  }

  /** Workflows of a project, and what the server says about a definition that cannot run. */
  function workflowsOf(
    project: string,
    method: string,
    rest: string[],
    input: Record<string, unknown>,
  ) {
    const [id, sub] = rest;
    if (sub === "versions") return versionsOf(project, method, id!, input);
    const definition = input.definition as Workflow["definition"] | undefined;
    if (definition && !(definition.start in (definition.nodes ?? {}))) {
      throw new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some values are not valid.",
        [{ field: "definition/start", issue: "no_such_node" }],
        "req_test",
      );
    }
    const mine = data.workflows.filter((w) => w.project === project);
    if (!id) {
      if (method === "GET") return mine;
      if (mine.some((w) => w.name === input.name)) {
        throw new ApiError(409, "CONFLICT", "That name is already used.", [], "req_test");
      }
      const created = {
        description: "",
        ...input,
        id: `wfl_${data.workflows.length + 1}`,
        project_id: project,
        project,
      } as Workflow & { project: string };
      data.workflows.push(created);
      return created;
    }
    // Like the server: lists only for the collection, one by id for reading.
    const found = mine.find((w) => w.id === id) ?? fail();
    if (method === "DELETE") {
      data.workflows.splice(data.workflows.indexOf(found), 1);
      // As on the server, a workflow takes its runs with it.
      data.executions = data.executions.filter((e) => e.workflow_id !== id);
      return undefined;
    }
    if (method === "PATCH") Object.assign(found, input);
    return found;
  }

  /** Versions kept from a workflow's draft. */
  function versionsOf(
    project: string,
    method: string,
    workflow: string,
    input: Record<string, unknown>,
  ) {
    const found = data.workflows.find((w) => w.id === workflow && w.project === project) ?? fail();
    const mine = data.versions.filter((v) => v.workflow_id === workflow);
    if (method === "GET") return [...mine].reverse();
    const created = {
      id: `ver_${data.versions.length + 1}`,
      workflow_id: workflow,
      project,
      number: mine.length + 1,
      definition: structuredClone(found.definition),
      note: String(input.note ?? ""),
      created_by: "usr_1",
      created_at: "2026-01-01T00:00:00Z",
    };
    data.versions.push(created);
    return created;
  }

  /** Deployments of an environment: asking, approving, rejecting and going back. */
  function deploymentsOf(
    environment: string,
    method: string,
    parts: string[],
    input: Record<string, unknown>,
  ) {
    const [id, action] = parts;
    const mine = data.deployments.filter((d) => d.environment_id === environment);
    if (!id) {
      if (method === "GET") return [...mine].reverse();
      const workflow = String(input.workflow);
      const version = Number(input.version);
      if (!data.versions.some((v) => v.workflow_id === workflow && v.number === version))
        throw notFound();
      const production = data.environments.find((e) => e.id === environment)?.kind === "production";
      if (
        production &&
        mine.some((d) => d.workflow_id === workflow && d.status === "pending_approval")
      ) {
        throw new ApiError(
          409,
          "CONFLICT",
          "A version of this workflow already waits for approval.",
          [],
          "req_test",
        );
      }
      if (!production) supersede(environment, workflow);
      const created = deployment(
        environment,
        workflow,
        version,
        production ? "pending_approval" : "active",
      );
      data.deployments.push(created);
      return created;
    }
    const found = mine.find((d) => d.id === id) ?? fail();
    if (action === "rollback") {
      if (found.status !== "active")
        throw new ApiError(
          409,
          "CONFLICT",
          "Only the live version can be rolled back.",
          [],
          "req_test",
        );
      const before = [...mine]
        .reverse()
        .find(
          (d) =>
            d.workflow_id === found.workflow_id &&
            d.status === "superseded" &&
            d.version !== found.version,
        );
      if (!before)
        throw new ApiError(
          409,
          "CONFLICT",
          "There is no earlier version to go back to.",
          [],
          "req_test",
        );
      found.status = "rolled_back";
      const created = {
        ...deployment(environment, found.workflow_id, before.version, "active"),
        rollback_of: found.id,
      };
      data.deployments.push(created);
      return created;
    }
    if (found.status !== "pending_approval")
      throw new ApiError(409, "CONFLICT", "That was decided already.", [], "req_test");
    if (action === "approve") {
      if (found.requested_by === "usr_1") {
        throw new ApiError(
          403,
          "SELF_APPROVAL_NOT_ALLOWED",
          "Someone else has to approve this.",
          [],
          "req_test",
        );
      }
      supersede(environment, found.workflow_id);
      found.status = "active";
    } else {
      found.status = "rejected";
      found.note = (input.note as string | undefined) ?? null;
    }
    found.decided_by = "usr_1";
    found.decided_at = "2026-01-01T00:01:00Z";
    return found;
  }

  function supersede(environment: string, workflow: string) {
    for (const d of data.deployments) {
      if (d.environment_id === environment && d.workflow_id === workflow && d.status === "active") {
        d.status = "superseded";
      }
    }
  }

  function deployment(
    environment: string,
    workflow: string,
    version: number,
    status: Deployment["status"],
  ): Deployment {
    return {
      id: `dep_${data.deployments.length + 1}`,
      environment_id: environment,
      workflow_id: workflow,
      version,
      status,
      requested_by: requester,
      decided_by: status === "active" ? requester : null,
      note: null,
      rollback_of: null,
      requested_at: "2026-01-01T00:00:00Z",
      decided_at: status === "active" ? "2026-01-01T00:00:00Z" : null,
    };
  }

  /** Runtimes of an environment: made with a token that shows once, revoked, and what they sent. */
  function runtimesOf(
    environment: string,
    method: string,
    parts: string[],
    input: Record<string, unknown>,
  ) {
    const [id, rawAction] = parts;
    // The query string is not part of the route.
    const action = rawAction?.split("?")[0];
    const mine = data.runtimes.filter((r) => r.environment_id === environment);
    if (!id) {
      if (method === "GET") return mine;
      const name = String(input.name ?? "").trim();
      const seconds = Number(input.poll_seconds ?? 30);
      if (seconds < 5 || seconds > 3600) {
        throw new ApiError(
          422,
          "VALIDATION_FAILED",
          "Some values are not valid.",
          [{ field: "poll_seconds", issue: "must_be_5_to_3600" }],
          "req_test",
        );
      }
      if (mine.some((r) => r.name === name)) {
        throw new ApiError(409, "CONFLICT", "That name is already used.", [], "req_test");
      }
      const created: Runtime = {
        id: `rtm_${data.runtimes.length + 1}`,
        environment_id: environment,
        name,
        poll_seconds: seconds,
        status: "pending",
        enrolled_at: null,
        last_seen_at: null,
        bundle_sequence: null,
        buffered: 0,
        dropped: 0,
        created_at: "2026-01-01T00:00:00Z",
      };
      data.runtimes.push(created);
      return {
        ...created,
        enrolment_token: `axe1.org_1.${created.id}.secret-${created.id}`,
        enrolment_valid_hours: 24,
      };
    }
    const found = mine.find((r) => r.id === id) ?? fail();
    if (action === "revoke") {
      found.status = "revoked";
      return found;
    }
    if (action === "readings") {
      return data.runtimeReadings.filter((r) => r.runtime_id === id);
    }
    throw notFound();
  }

  /** Members of an organization and what each was given. */
  function membersOf(
    organization: string,
    method: string,
    parts: string[],
    input: Record<string, unknown>,
  ) {
    const mine = data.members.filter((m) => m.organization === organization);
    const [id, action, binding] = parts;
    if (!id) {
      if (method === "GET") return mine;
      const user = String(input.user_id ?? "");
      if (!user.startsWith("usr_")) {
        throw new ApiError(
          422,
          "VALIDATION_FAILED",
          "Some values are not valid.",
          [{ field: "user_id", issue: "not a valid id" }],
          "req_test",
        );
      }
      if (mine.some((m) => m.user_id === user)) {
        throw new ApiError(409, "CONFLICT", "That person is already a member.", [], "req_test");
      }
      const created = {
        id: `mbr_${data.members.length + 1}`,
        user_id: user,
        display_name: null,
        status: "active" as const,
        role_bindings: [],
        organization,
      };
      data.members.push(created);
      return { id: created.id, user_id: user };
    }
    const found = mine.find((m) => m.id === id) ?? fail();
    if (action === "status") {
      found.status = input.status as Member["status"];
      return { id, status: found.status };
    }
    if (action !== "role-bindings") throw notFound();
    if (method === "DELETE") {
      found.role_bindings = found.role_bindings.filter((b) => b.id !== binding);
      return { id: binding };
    }
    if (found.user_id === "usr_1") {
      throw new ApiError(
        403,
        "PERMISSION_DENIED",
        "You cannot change your own access.",
        [],
        "req_test",
      );
    }
    const created: Binding = {
      id: `rb_${found.role_bindings.length + 1}`,
      role: String(input.role),
      scope_type: input.scope_type as Binding["scope_type"],
      scope_id: String(input.scope_id),
      expires_at: (input.expires_at as string | null) ?? null,
    };
    found.role_bindings.push(created);
    return created;
  }

  /** The trail, paged like the server: newest first, a cursor that is the last id shown. */
  function auditOf(path: string) {
    const query = new URLSearchParams(path.split("?")[1] ?? "");
    const limit = Number(query.get("limit") ?? 50);
    const before = query.get("before");
    const action = query.get("action");
    const outcome = query.get("outcome");
    let list = data.audit.filter(
      (e) => (!action || e.action.startsWith(action)) && (!outcome || e.outcome === outcome),
    );
    if (before) list = list.slice(list.findIndex((e) => e.id === before) + 1);
    const events = list.slice(0, limit);
    return { events, next: list.length > limit ? events[events.length - 1]!.id : null };
  }

  /** Runs and the executions list of an environment. */
  function runsOf(
    environment: string,
    method: string,
    parts: string[],
    input: Record<string, unknown>,
  ) {
    const [collection, id, action] = parts;
    const mine = data.executions.filter((e) => e.environment === environment);
    if (collection === "executions") {
      if (!id) return mine;
      return mine.find((e) => e.id === id) ?? fail();
    }
    // workflows/{id}/run
    const workflow = data.workflows.find((w) => w.id === id) ?? fail();
    if (action !== "run" || method !== "POST") throw notFound();
    const live = data.deployments.find(
      (d) => d.environment_id === environment && d.workflow_id === id && d.status === "active",
    );
    const kind = data.environments.find((e) => e.id === environment)?.kind;
    if (kind === "production" && !live) {
      throw new ApiError(
        409,
        "CONFLICT",
        "This workflow is not deployed to this environment.",
        [],
        "req_test",
      );
    }
    const key = (input.idempotency_key as string | undefined) ?? null;
    const same = key ? mine.find((e) => e.idempotency_key === key && e.workflow_id === id) : null;
    if (same) return { execution: same, created: false };
    const failed = outcome === "failed";
    const steps = outline(workflow.definition).map((row, index, all) => ({
      node: row.id,
      status:
        outcome === "running"
          ? ("running" as const)
          : failed && index === all.length - 1
            ? ("failed" as const)
            : ("succeeded" as const),
      attempt: 1,
      input: row.kind === "Call" ? { method: "POST" } : null,
      output: row.kind === "Call" ? { status: 201 } : { value: 24.5 },
      error:
        failed && index === all.length - 1
          ? { class: "authorization", message: "the connection does not allow writes" }
          : null,
      started_at: "2026-01-01T00:00:00Z",
      finished_at: "2026-01-01T00:00:01Z",
    }));
    const created = {
      id: `exe_${data.executions.length + 1}`,
      environment_id: environment,
      environment,
      workflow_id: id!,
      version: live?.version ?? null,
      status: outcome,
      input: (input.input as Record<string, unknown>) ?? {},
      idempotency_key: key,
      error: failed
        ? { class: "authorization", message: "the connection does not allow writes" }
        : null,
      started_at: "2026-01-01T00:00:00Z",
      finished_at: outcome === "running" ? null : "2026-01-01T00:00:02Z",
      steps,
    };
    data.executions.unshift(created);
    return { execution: created, created: true };
  }

  /** Assets and data points: the two collections the device registry adds. */
  function registry(
    collection: string,
    method: string,
    environment: string,
    rest: string[],
    input: Record<string, unknown>,
  ): unknown {
    const [id, action] = rest;
    const prefix = collection === "assets" ? "ast" : "dpt";
    const list = (collection === "assets" ? data.assets : data.dataPoints) as {
      id: string;
      environment_id: string;
    }[];
    if (!id) {
      if (method === "GET") return list.filter((item) => item.environment_id === environment);
      const created = {
        description: "",
        unit: "",
        value_path: "",
        ...input,
        id: `${prefix}_${list.length + 1}`,
        environment_id: environment,
      };
      list.push(created);
      return created;
    }
    // Like the server, which lists these and has no route for one.
    if (method === "GET") throw notFound();
    const found = list.find((item) => item.id === id) ?? fail();
    if (action === "read") return reading;
    if (method === "DELETE") {
      list.splice(list.indexOf(found), 1);
      if (collection === "assets") {
        data.dataPoints = data.dataPoints.filter((p) => p.asset_id !== id);
      }
      return undefined;
    }
    if (method === "PATCH") Object.assign(found, input);
    return found;
  }

  async function handle(method: string, path: string, body?: unknown): Promise<unknown> {
    calls.push({ method, path, body });
    const failing = failures.findIndex((f) => f.method === method && path.endsWith(f.suffix));
    if (failing >= 0) throw failures.splice(failing, 1)[0]!.error;

    const parts = path.split("/").slice(1);
    const [root, organization] = parts;
    const input = (body ?? {}) as Record<string, unknown>;
    if (path === "/me") {
      return {
        user: { id: "usr_1", display_name: "Ada Rivera" },
        memberships: data.organizations.map((o, i) => ({
          id: `mbr_${i + 1}`,
          organization_id: o.id,
          status: "active",
        })),
      };
    }
    if (root !== "organizations") throw notFound();
    if (parts.length === 1) {
      const created = { id: `org_${data.organizations.length + 1}`, name: String(input.name) };
      data.organizations.push(created);
      return created;
    }
    const org = organization!;
    if (parts.length === 2) return data.organizations.find((o) => o.id === org) ?? fail();
    if (parts[2] === "connectors") return data.manifests;
    if (parts[2] === "roles") return ROLES;
    if (parts[2]?.startsWith("audit-events")) return auditOf(path);
    if (parts[2] === "members") return membersOf(org, method, parts.slice(3), input);
    if (parts[2] === "workspaces" && parts.length === 3) {
      if (method === "GET") return data.workspaces.filter((w) => w.organization === org);
      const created = {
        id: `wsp_${data.workspaces.length + 1}`,
        name: String(input.name),
        organization: org,
      };
      data.workspaces.push(created);
      return created;
    }
    if (parts[2] === "workspaces") {
      const workspace = parts[3]!;
      if (method === "GET") return data.projects.filter((p) => p.workspace_id === workspace);
      const created = {
        id: `prj_${data.projects.length + 1}`,
        workspace_id: workspace,
        name: String(input.name),
      };
      data.projects.push(created);
      return created;
    }
    const project = parts[3]!;
    if (parts[4] === "workflows") return workflowsOf(project, method, parts.slice(5), input);
    if (parts.length === 5) {
      if (method === "GET") return data.environments.filter((e) => e.project_id === project);
      const created = {
        ...(input as { name: string; kind: Environment["kind"] }),
        id: `env_${data.environments.length + 1}`,
        project_id: project,
      };
      data.environments.push(created);
      return created;
    }
    const environment = parts[5]!;
    const collection = parts[6];
    if (collection === "workflows" || collection === "executions") {
      return runsOf(environment, method, parts.slice(6), input);
    }
    if (collection === "runtimes") return runtimesOf(environment, method, parts.slice(7), input);
    if (collection === "deployments")
      return deploymentsOf(environment, method, parts.slice(7), input);
    if (collection === "deliveries" || collection === "notifications") {
      return notificationsOf(environment, method, parts.slice(6), input);
    }
    if (collection === "assets" || collection === "data-points") {
      return registry(collection, method, environment, parts.slice(7), input);
    }
    const [id, action] = parts.slice(7);
    if (id === "test" && !action) return testResult;
    if (action === "test") return testResult;
    if (!id) {
      if (method === "GET") {
        return data.connections.filter((c) => c.environment === environment);
      }
      const created = {
        id: `conn_${data.connections.length + 1}`,
        environment,
        environment_id: environment,
        connector_id: String(input.connector_id),
        connector_version: "0.1.0",
        name: String(input.name),
        config: input.config as Record<string, unknown>,
        writes: Boolean(input.writes),
        credentials: Object.keys((input.credentials ?? {}) as object).map((name) => ({
          name,
          version: 1,
          updated_at: null,
        })),
      };
      data.connections.push(created);
      return created;
    }
    const found = data.connections.find((c) => c.id === id) ?? fail();
    if (method === "DELETE") {
      data.connections.splice(data.connections.indexOf(found), 1);
      return undefined;
    }
    if (method === "PATCH") Object.assign(found, { ...input, credentials: found.credentials });
    return found;
  }

  const notFound = () => new ApiError(404, "NOT_FOUND", "Not found.", [], "req_test");
  const fail = (): never => {
    throw notFound();
  };

  const api: Api = {
    get: (path) => handle("GET", path) as never,
    post: (path, body) => handle("POST", path, body) as never,
    patch: (path, body) => handle("PATCH", path, body) as never,
    delete: (path) => handle("DELETE", path) as never,
  };

  return {
    ...api,
    data,
    calls,
    /** The next matching call is refused. */
    failNext(
      method: string,
      suffix: string,
      error = new ApiError(500, "INTERNAL", "Something went wrong.", [], "req_test"),
    ) {
      failures.push({ method, suffix, error });
    },
    answerTests(result: Partial<TestResult>) {
      testResult = { ...testResult, ...result };
    },
    /** What the next readings answer. */
    answerReadings(next: Reading) {
      reading = next;
    },
    /** The provider refuses test messages from now on, or takes them again with null. */
    answerMessages(next: { class: string; message: string } | null) {
      refusal = next;
    },
    /** Who the next deployment requests come from: usr_1 is the person at the screen. */
    requestsFrom(subject: string) {
      requester = subject;
    },
    /** A runtime enrols and reports, as the device would. */
    hear(runtime: string, change: Partial<Runtime>) {
      const found = data.runtimes.find((r) => r.id === runtime) ?? fail();
      Object.assign(found, change);
    },
    /** How the next runs end. */
    answerRuns(next: "running" | "succeeded" | "failed") {
      outcome = next;
    },
  };
}
