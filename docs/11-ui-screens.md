# 11 - Screens of the first vertical slice

The guide for building the web app. Pictures are in [design/exports](../design/exports), tokens in [design/tokens.json](../design/tokens.json), and the generator in [design/build.py](../design/build.py). The screens are a first pass `[rec]`: they have not been tested with users.

Status of the backend behind them: `GET /me` and the organization, workspace, project and environment calls exist (see 07). Every other call listed here is planned and its contract may still change.

## Rules for all screens

- **The server decides.** Hide or disable controls the caller lacks permission for, but never treat that as protection. A `403` must still be handled.
- **Tenant context** comes from the selected organization and is shown in the sidebar at all times.
- **Environment badge** in the top bar is always visible. Production is red and labelled, so a change is never made there by mistake.
- **Status is never colour alone.** Every badge carries a word.
- **Secrets are write only.** A stored secret shows as "Stored", never as a masked copy of the value.
- **Errors** show the safe message, the error class when there is one, and the request id.
- **Every list** needs four states: loading (skeleton rows), empty (what this is and the action that fills it), error (message, request id, retry) and filled. Only the filled state is drawn so far.
- **Layout:** 1440 x 900 reference, sidebar 232 px, top bar 56 px, content padding 24 px. Narrow screens are not designed yet.
- **Theme:** every colour is a token with a light and a dark value. Do not hard-code colours.

## Screens

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 01 | [Sign in](../design/exports/01-sign-in.png) | `/sign-in` | none | redirect to the identity provider, then `GET /me` |
| 02 | [Projects](../design/exports/02-projects.png) | `/organizations/{org}` | `organization.view`; `workspace.create` and `project.create` for the two buttons | `GET /me`, `GET` and `POST /organizations/{org}/workspaces`, `GET` and `POST /organizations/{org}/workspaces/{ws}/projects` |
| 03 | [Connections](../design/exports/03-connections.png) | `/projects/{project}/connections` | `connection.view` | `GET .../environments/{env}/connections` (environment selected in the shell) |
| 04 | [New connection](../design/exports/04-new-connection.png) | `/projects/{project}/connections/new` | `organization.view`, `connection.create`, `connection.test` | `GET /organizations/{org}/connectors` (the organization selected in the shell; field order from `ui_schema`), `POST .../environments/{env}/connections/test`, `POST .../environments/{env}/connections` |
| 05 | [Workflow designer](../design/exports/05-workflow-designer.png) ([dark](../design/exports/09-workflow-designer-dark.png)) | `/projects/{project}/workflows/{workflow}` | `integration.design`, `integration.test`, `deployment.create` | `POST /workflows/{id}/versions`, `POST /workflows/{id}/test`, `POST /deployments` |
| 06 | [Notification channel](../design/exports/06-notification-channel.png) | `/projects/{project}/notifications/new` | `notification.manage`, `notification.test` | `GET /notification-providers`, `POST /channels/test`, `POST /channels` |
| 07 | [Execution](../design/exports/07-execution.png) | `/projects/{project}/executions/{run}` | not decided, see below | `GET /executions/{run}` |
| 08 | [Alerts](../design/exports/08-alerts.png) | `/projects/{project}/alerts` | not decided, see below | `GET /alerts`, `POST /alerts/{id}/acknowledge`, `POST /alerts/{id}/resolve` |

## Behaviour that the picture does not show

**Sign in.** There is no password field (ADR-004). After the redirect returns, call `GET /me`. With no memberships, show a "you are not in an organization yet" state with the choice to create one (`POST /organizations`).

**New connection.** The form fields come from the connector manifest (05), not from hand-written screens. "Test connection" sends the unsaved settings, stores nothing, and shows each step with its result and duration. The drawn result is the failure case. Save stays available after a failed test, with a warning.

**Workflow designer.** Editing creates a draft version; the running version does not change. "Request deployment" asks for approval when the target is production. Leaving with unsaved changes asks first. The canvas in this pass is a single vertical path; branches are not designed yet.

**Notification channel.** "Send test message" is rate limited by the server. The preview renders the template with sample values only.

**Execution.** Input and output are shown after redaction by the server. The client never receives the redacted values.

**Alerts.** Acknowledge and resolve are audited. A resolved alert has no actions.

## Gaps found while drawing

1. 07 says executions are read with `workflow.execute` or a "read scope" and alerts are handled with an "operator scope", but the catalogue in 04 and the `authz` crate has neither scope. Screens 07 and 08 need both to be defined first, in one place.
2. The "Needs attention" table on the Projects screen (alerts, failing channels, pending approvals) has no endpoint yet.

## Not designed yet

Member and role management, audit log, device and data point registry, workflow list, execution list, settings, narrow layouts, and the loading, empty and error states.
