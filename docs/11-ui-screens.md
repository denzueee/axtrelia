# 11 - Screens

The guide for building the web app. Pictures are in [design/exports](../design/exports), tokens in [design/tokens.json](../design/tokens.json), and the screens are generated from [design/screens.py](../design/screens.py). They are a mockup `[rec]`: nobody outside the project has tested them.

The mockup draws the product as it is meant to be, which is more than the backend does. Built today: `GET /me`, organizations, workspaces, projects, environments, members and roles, the connector catalogue and connections (see [07](07-api-conventions.md)). Every other call named here is planned and its contract may still change.

## Rules for all screens

- **The server decides.** Hide or disable controls the caller lacks permission for, but never treat that as protection. A `403` must still be handled.
- **Tenant context** is the organization, workspace and project shown at the top of the sidebar on every signed-in screen. The switcher there changes all three.
- **Environment switcher** in the top bar is always visible and always labelled. Production is red, so a change is never made there by mistake.
- **Status is never colour alone.** Every badge carries a word, and every chart with two colours has a legend.
- **Show the data, not only its health.** A device shows its value, trend and limit. A run shows its steps and timing. A workflow shows its shape.
- **A silent source has no value.** Show a dash and stop the trend line; do not repeat the last reading.
- **Secrets are write only.** A stored secret shows as "Stored", never as a masked copy of the value.
- **Errors** show the safe message, the error class when there is one, and the request id.
- **Every list** needs four states: loading (skeleton rows), empty (what this is and the action that fills it), error (message, request id, retry) and filled. Only the filled state is drawn so far.
- **Layout:** 1440 wide reference, sidebar 248 px, top bar 64 px, content padding 28 px. Narrow screens are not designed yet.
- **Theme:** every colour is a token. Do not hard-code colours.

## Screens

The menu has four groups: Monitor (Dashboard, Devices, Alerts), Build (Workflows, Connections, Notifications), Operate (Deployments, Devices, Runtimes, Runs) and Govern (Members, Audit log, Settings).

Below, `{env}` stands for `/organizations/{org}/projects/{project}/environments/{env}`.

### Public and sign-in

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 01 | [Landing](../design/exports/01-landing.png) | `/` | none | none |
| 02 | [Sign in](../design/exports/02-sign-in.png) | `/sign-in` | none | redirect to the identity provider |
| 03 | [Identity provider](../design/exports/03-identity-provider.png) | the provider's own | none | not ours; drawn to show where the password goes |
| 04 | [Create organization](../design/exports/04-create-organization.png) | `/welcome` | signed in | built: `GET /me`, `POST /organizations`, `POST .../workspaces`, `.../projects`, then `.../environments` for staging and production |

### Monitor

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 05 | [Dashboard](../design/exports/05-dashboard.png) | `/projects/{project}` | `device.view`, `connection.view` | built from the lists the other screens use: connections, assets, data points, runtimes, runs, deployments, messages. "Needs attention" is worked out on the screen from them, not stored; alerts with acknowledge and resolve are not built. Each list is loaded on its own: a person whose role does not read one (a `403`) gets the rest, and that tile says "your role does not show this" instead of a count. "Recent messages" counts the latest 20 only |
| 06 | [Devices](../design/exports/06-devices.png) | `/projects/{project}/devices` | `device.view`, `device.manage` to change, `device.command.read` to read | built: `GET {env}/assets`, `GET {env}/data-points`, `POST {env}/data-points/{point}/read`; planned: latest stored readings |
| 07 | [Device](../design/exports/07-device.png) | `/projects/{project}/devices/{point}` | `device.view` | planned: reading history, register map |
| 08 | [Alerts](../design/exports/08-alerts.png) | `/projects/{project}/alerts` | not decided, see below | `GET /alerts`, `POST /alerts/{id}/acknowledge`, `.../resolve` |

### Build

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 09 | [Workflows](../design/exports/09-workflows.png) | `/projects/{project}/workflows` | `workflow.view`; `integration.design` to create | built: `GET`, `POST /projects/{project}/workflows`, `PATCH`, `DELETE .../{workflow}`, `POST {env}/workflows/{workflow}/run`. The built screen lists each workflow with its steps in order; creating or editing one opens the designer, screen 10 |
| 10 | [Workflow designer](../design/exports/10-workflow-designer.png) | `/projects/{project}/workflows/{workflow}` | `integration.design`, `integration.test`, `deployment.create` | built: the canvas, the node panel and the JSON tab (see below). Versions and deployments are on screen 13; `.../test` is planned |
| 14 | [Connections](../design/exports/14-connections.png) | `/projects/{project}/connections` | `connection.view`, `connection.test` to test | built: `GET {env}/connections`, `POST {env}/connections/{connection}/test` |
| 15 | [New connection](../design/exports/15-new-connection.png) | `/projects/{project}/connections/new` | `connection.create`, `connection.test`, `secret.manage` for credentials | built: `GET /organizations/{org}/connectors`, `POST {env}/connections/test`, `POST {env}/connections` |
| 16 | [Notifications](../design/exports/16-notifications.png) | `/projects/{project}/notifications` | `notification.view`; `notification.test` | built: channels (connections of a messaging provider), `POST {env}/notifications/test`, `GET {env}/deliveries`. Routing rules and the template preview are not built |

### Operate

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 11 | [Runs](../design/exports/11-runs.png) | `/projects/{project}/runs` | `workflow.view` | built: `GET {env}/executions`; refreshes while a run is going |
| 12 | [Run](../design/exports/12-run.png) | `/projects/{project}/runs/{run}` | `workflow.view` | built: `GET {env}/executions/{run}`: every step with its input, output and error |
| 13 | [Deployments](../design/exports/13-deployments.png) | `/projects/{project}/deployments` | `deployment.create`, `deployment.promote` to request production, `workflow.approve`, `deployment.rollback` | built: `GET`, `POST {project}/workflows/{workflow}/versions`, `GET`, `POST {env}/deployments`, `.../approve`, `.../reject`, `.../rollback`. One card per workflow with its versions, the request that waits, and the history; the Runs screens show which version a run used |

| 20 | Runtimes | `/projects/{project}/runtimes` | `runtime.view`; `runtime.manage` to add and revoke | built: `GET`, `POST {env}/runtimes` (the token and the command to run on the device show once, then are gone), `POST {env}/runtimes/{runtime}/revoke`, `GET {env}/runtimes/{runtime}/readings`. One card per runtime with Online, Offline, Waiting for enrolment or Revoked, when it was last heard, the bundle it runs, what waits to be sent and what was dropped; the list refreshes every 15 seconds. Not in the exported mockups |

### Govern

| # | Screen | Route | Permission | API calls |
|---|---|---|---|---|
| 17 | [Members](../design/exports/17-members.png) | `/members` | `organization.manage` | built: `GET`, `POST /organizations/{org}/members`, `GET .../roles`, `POST .../members/{member}/status`, `POST .../role-bindings`, `DELETE .../role-bindings/{binding}`. A card per person with their roles and what each covers by name, an end date when there is one, suspend and reactivate, a form to give a role (no role is chosen to start with, so one click cannot give ownership; what the role may do is one click away, the place chosen by name) and removal after a second press. The person to add is found by the user id they read in Settings. Opens inside the project frame, as the app has no organization-level frame yet |
| 18 | [Audit log](../design/exports/18-audit-log.png) | `/audit` | `audit.view` | built: `GET /organizations/{org}/audit-events`. A table newest first (when, who, action, on what, outcome in words: Allowed, Refused, Failed), filters by action prefix and outcome, details on request, and older entries loaded 50 at a time |
| 19 | [Settings](../design/exports/19-settings.png) | `/settings` | `workspace.create`, `project.create`, `project.manage` to add | built: your account (the user id to send to an administrator), the workspaces, projects and environments with a form to add each (`POST .../workspaces`, `.../projects`, `.../environments`); the frame's switchers update at once. The page is open to every member; a form the role may not use is refused with the reason when sent, and the refusal is in the audit log. Planned: rename and delete |

## Built in the web app

`frontend/` has screens 02, 04, 06, 09, 11, 12, 14, 15 and 16, plus editing and deleting a connection and creating and editing assets and data points, which the mockup does not draw. The other menu entries appear when the backend has their data.

| Route | Screen |
|---|---|
| `/sign-in`, `/callback` | sign-in with the identity provider (authorization code with PKCE) |
| `/` | opens the first project the caller can see, or onboarding |
| `/welcome` | create an organization, or finish one that has no project |
| `/o/{org}/p/{project}/e/{env}/connections` | list, test, delete |
| `.../connections/new`, `.../connections/{connection}` | create and edit |
| `.../notifications` | channels with a test message, and the recent messages with their state and the run that sent them |
| `.../notifications/new`, `.../notifications/{channel}` | create and edit a channel: only messaging providers are offered, and there is no "allow writes" switch. Channels are kept off the Connections screen |
| `.../devices` | assets with their data points; read one, or all of an asset; delete |
| `.../devices/new`, `.../devices/{asset}` | create and edit an asset |
| `.../devices/{asset}/points/new`, `.../devices/{asset}/points/{point}` | create and edit a data point: its input fields come from the operation's schema, in the order of `ui_schema.order.input` |

The app opens a staging environment first and never production by default. Stored credentials are not sent to changed settings: the form asks for them again, as the API requires.

### Serving it

The app is static files and expects the API on its own origin under `/api`, so no cross-origin rules are needed. A reverse proxy must send `/api` to control-api, serve `index.html` for unknown paths, and serve a `config.json` with the installation's `issuer` and public `clientId`. The built page carries a content security policy that allows scripts only from the app; set the remaining security headers (`frame-ancestors`, `Strict-Transport-Security`, `X-Content-Type-Options`) on the proxy, since a `<meta>` tag cannot. Register `<origin>/*` as redirect URI for a public client that requires PKCE, and give its tokens the API audience.

## Themes

Light is the default and [dark](../design/exports/20-dashboard-dark.png) follows the system. Three other accents are drawn on the dashboard so one can be chosen: [ember](../design/exports/21-dashboard-ember.png), [violet](../design/exports/22-dashboard-violet.png) and [ink](../design/exports/23-dashboard-ink.png). The one that is not chosen is removed from the tokens.

## Behaviour that the picture does not show

**Sign in.** Our app has no password field (ADR-004). After the redirect returns, call `GET /me`. With no memberships, go to Create organization.

**Dashboard.** Every panel links to the screen that holds its detail. A panel that fails to load shows its own error and does not blank the page.

**Devices.** Read-only. There is no control that writes to equipment.

**New connection.** The form fields come from the connector manifest (05), not from hand-written screens. The name and "Allow writes" are on every connection, whatever its connector. "Test connection" sends the unsaved settings, stores nothing, and shows each step with its result and duration. Save stays available after a failed test, with a warning.

**Workflow designer.** Editing changes the draft; the running version does not change, and deploying to production asks for approval (screen 13). Built: nodes laid out in rows by distance from the start, each a button; an "Add" button per node kind; a panel for the picked node with its fields, a menu for where it goes next (two for a decision), rename, "Make this the start" and delete after a second press; nodes the server found a problem with are marked, and nodes nothing leads to are dashed and labelled. The JSON tab is the same definition as text, for what the panel does not cover; the definition is the only state, so both tabs always agree. Leaving the browser tab with unsaved changes asks first; moving inside the app does not yet, because the router in use cannot block a move. Not built: dragging nodes or drawing connections with the pointer (connections are chosen from a menu, which also works by keyboard), a test run from the designer.

**Notifications.** "Send test" is rate limited by the server. The preview renders the template with sample values only.

**Run.** Input and output are shown after redaction by the server. The client never receives the redacted values.

**Alerts.** Acknowledge and resolve are audited. A resolved alert has no actions.

**Deployments.** The person who requests a production deployment cannot approve it, so their Approve button is unavailable. While a request waits, no second one is offered.

## Gaps found while drawing

1. Alerts are handled with an "operator scope" that the catalogue in 04 and the `authz` crate do not have; screen 08 needs it defined first. (Reading workflows and runs is settled: `workflow.view`.)
2. The Dashboard and Device screens need reading history, which no endpoint in 07 provides yet. The built Devices screen shows only a reading taken on demand, and says "Not read yet" until then.
3. Renaming and deleting an organization are drawn in Settings and have no endpoint.
4. The app cannot ask what the caller is allowed to do, so it shows every control and reports the `403`. Hiding controls needs the effective permissions for a scope, from `GET /me` or an endpoint of their own.

## Not designed yet

Narrow layouts, the loading, empty and error states, the switcher menu and creating further projects, role editing, invitations, and the alert rule editor.
