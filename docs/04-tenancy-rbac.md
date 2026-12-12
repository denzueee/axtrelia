# 04 - Tenancy and RBAC

## Hierarchy (software resources)

```
Account            billing owner; may own several organizations
 └─ Organization   = tenant, isolation boundary
     └─ Workspace  grouping of projects and shared resources
         └─ Project
             └─ Environment   dev, staging, production (configurable names, fixed kinds)
```

Physical topology (site, building, floor, area, asset, device, data point) is a separate tree owned by the organization and linked to projects. It is not part of the software hierarchy.

## Ownership and sharing

| Resource | Owner level | Shared down | Shared across |
|---|---|---|---|
| Connector install | organization | all workspaces | no |
| Connection | environment | no | another environment only by explicit share grant, recorded in audit (not built) |
| Secret | environment | no | no |
| Notification provider config | organization or project | inherited by default | mandatory org policies cannot be overridden below |
| Workflow | project | no | sub-workflow reference needs a grant |
| Asset topology | organization | readable by project links | no |

## Isolation rules

1. A tenant context is created only after the server proves an **active membership** of the authenticated user in the requested organization. The organization may be named by the caller (path or header), but that is only a selector: it is never trusted without the membership lookup, and it is never read from a request body.
2. Every repository function runs on the connection of a transaction opened with `shared_infra::db::begin`. The row-level-security context (`RlsContext`) has private fields and is built only by the auth middleware and the runtime job loader, so a repository function cannot be given an unproven organization. Functions that also take an `OrganizationId` do so for readable queries and composite keys; the database still decides what is visible.
3. Each database transaction sets `app.subject`, `app.user_id` and `app.organization_id` as transaction-local settings; RLS policies compare them with the rows. A connection without the settings sees zero rows. See 06-data-model.md.
4. Background jobs, events, notifications and runtime messages carry `organization_id` and re-establish context before work.
5. Objects fetched by ID are checked against the context. A mismatch returns `404`, not `403`, to avoid confirming existence.
6. Cache keys, object-storage paths and secret paths are prefixed by organization.

## Roles (defaults, copyable into custom roles)

Platform Super Admin is a platform-operator role outside tenants and has no data access without a logged break-glass grant `[rec]`.

| Role | Intent |
|---|---|
| Organization Owner | everything in the organization, including deletion and billing link |
| Organization Admin | manage members, workspaces, policies; no secret values |
| Workspace Admin | manage a workspace and its projects |
| Project Admin | manage a project |
| Integration Developer | design connections and workflows, test in dev and staging |
| Operator | run, pause, acknowledge; read-only on definitions |
| Security Administrator | policies, access reviews, secrets metadata, audit |
| Auditor | read audit and configuration, no changes |
| Analyst | read data and executions |
| Viewer | read dashboards and metadata, never secret values |

## Permission catalogue (excerpt, extended as modules land)

`resource.action` names. The catalogue lives in code and is exported to the UI; custom roles pick from it and cannot invent entries.

organization.view, organization.manage, workspace.create, workspace.delete, project.create, project.manage, connection.view, connection.create, connection.update, connection.delete, connection.test, secret.view_metadata, secret.manage, integration.design, integration.test, integration.publish, workflow.view, workflow.execute, workflow.approve, deployment.create, deployment.promote, deployment.rollback, device.view, device.manage, device.command.read, device.command.write, api.publish, api.consumer.manage, notification.view, notification.manage, notification.test, runtime.view, runtime.manage, audit.view, security.policy.manage.

## Matrix (D = default grant, - = none, S = scoped, e.g. non-production only)

| Permission | OrgOwner | OrgAdmin | ProjAdmin | IntegDev | Operator | SecAdmin | Auditor | Viewer |
|---|---|---|---|---|---|---|---|---|
| connection.view | D | D | D | D | D | D | D | D |
| connection.create/update | D | D | D | S | - | - | - | - |
| connection.test | D | D | D | S | S | - | - | - |
| secret.view_metadata | D | D | D | D | - | D | D | - |
| secret.manage | D | - | D | S | - | D | - | - |
| integration.design | D | D | D | D | - | - | - | - |
| integration.publish | D | D | D | S (non-prod) | - | - | - | - |
| workflow.view | D | D | D | D | D | - | D | D |
| workflow.execute | D | D | D | S | D | - | - | - |
| workflow.approve | D | - | D | - | - | D | - | - |
| deployment.create | D | D | D | S (non-prod) | - | - | - | - |
| deployment.promote (prod) | D | - | D | - | - | - | - | - |
| deployment.rollback | D | D | D | - | D | - | - | - |
| device.view | D | D | D | D | D | - | D | D |
| device.command.read | D | D | D | D | D | - | - | - |
| device.command.write | explicit grant plus policy plus approval, never default | | | | | | | |
| notification.view | D | D | D | D | D | - | D | D |
| notification.manage | D | D | D | S | - | - | - | - |
| runtime.view | D | D | D | D | D | - | D | D |
| runtime.manage (make, revoke) | D | D | D | S (non-prod) | - | - | - | - |
| audit.view | D | D | - | - | - | D | D | - |
| security.policy.manage | D | - | - | - | - | D | - | - |

Hard rules:

- IntegDev never receives production deployment by default.
- Operator never edits definitions.
- No role returns secret values through the API. Only the runtime resolves them.
- A grant has an optional expiry. Sensitive actions (production promote, device write) need a second approver who is not the requester.
- Deny wins over allow, and deny exists only for named guard rules.
- Nobody hands out more than they hold. Granting a role requires the caller to hold every permission in it, at least as wide in scope, restriction and lifetime (`authz::may_grant`).
- Removing access is easier than giving it, so admins can offboard people. Revoking a role, and suspending or reactivating a member, require the caller to hold only the role's governance permissions (`organization.manage`, `security.policy.manage`); the owner role requires all of it (`authz::may_remove`). An organization admin can therefore offboard a developer, but not an owner or a security administrator.
- Changes to access are serialised per organization and the caller's own access is read again inside the change, so two concurrent requests cannot both act on rights that one of them is taking away.
- Nobody changes their own membership or role bindings. Together with the rule above this keeps at least one permanent owner.
- Service accounts get a scope, an expiry and a role subset; they cannot hold more than their creator.

## Required negative tests (CI)

| ID | Case | Expect |
|---|---|---|
| N-01 | User of org A requests an org B connection by ID | 404 |
| N-02 | Body contains another `organization_id` | ignored; context wins |
| N-03 | Viewer GETs a connection with secrets | secret fields absent |
| N-04 | IntegDev calls production promote | 403, audit entry |
| N-05 | Operator PUTs a workflow | 403 |
| N-06 | Expired role grant | 403 |
| N-07 | Background job started for org A reads org B table | zero rows (RLS) |
| N-08 | Service account exceeds creator's permissions | rejected at creation |
| N-09 | Request without tenant setting hits DB | zero rows, error logged |
| N-10 | Device write without approval | blocked, audit entry |

Every new endpoint adds its row to a generated permission test table; the build fails when an endpoint has no declared permission. Built as `control_api::access`: a route cannot be added without its access, and `tests/api_hierarchy.rs` runs the unauthenticated, other-tenant and missing-permission cases for every declared route.

Covered today: N-01 (by workspace and project id), N-02, N-03, N-04 (an integration developer deploys outside production and is refused in it, `api_deployments.rs`), N-05 (an operator cannot design or change a workflow, `api_workflows.rs`), N-06, N-07 and N-09 (zero rows; logging the error is not done). The others need features that do not exist yet: N-08 service accounts, N-10 device writes.

Production deployments add a rule of their own: the person who asked for one cannot approve it (`403`, `SELF_APPROVAL_NOT_ALLOWED`, kept in the audit log as a denied `deployment.approve`). `deployment.promote` is held by the organization owner and the workspace admin; an organization admin cannot promote.

## Implementation notes (`backend/crates/authz`)

The decision logic is a pure function, `authz::decide(entitlements, request)`. It does no I/O and takes the current time as an input, so every rule is unit-tested without a database.

- The catalogue is the set of constants in `authz::permissions`; a custom role can only reference those. Unknown names do not parse.
- Default roles live in `authz::roles` and are built from the matrix above. `workspace_admin` and `analyst` are included besides the roles in the matrix.
- A grant is bound to a node (organization, workspace, project or environment) and covers that node and everything below it. A grant in another organization covers nothing.
- "S" in the matrix is `Restriction::NonProductionOnly`. It **fails closed**: if the target environment is unknown, the request is denied (`EnvironmentRequired`), so a caller cannot reach production by omitting the environment. Handlers that touch environment-scoped resources must supply the environment.
- Denials carry a reason (`NoGrant`, `Expired`, `ProductionNotAllowed`, `EnvironmentRequired`, `ApprovalRequired`) for audit records and messages. Reasons are not shown to clients beyond 403 or 404.
- `device.command.write` is held by no default role and always needs a recorded approval, even with an explicit grant.
- The organization an endpoint works in is selected by the caller, then proven by a membership loaded from the database. The selector is never trusted on its own; rule 1 above means the tenant context is created only after that proof.
