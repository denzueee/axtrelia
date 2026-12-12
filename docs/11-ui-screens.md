# 11 - Screens of the first vertical slice

The guide for building the web app. The design is the clickable mockup in [design/mockup](../design/mockup) (open `index.html`), with the colours of [design/tokens.json](../design/tokens.json). It is a second pass `[rec]` and has not been tested with users. The static screens of the first pass are superseded.

Status of the backend behind it: `GET /me`, the organization hierarchy, the connector catalogue and the connection calls exist (see 07). Every other call listed here is planned and its contract may still change.

## What changed from the first pass, and why

The first pass was lists and tables. It did not show what is connected to what, showed a temperature only as text, and drew a workflow as a stack of identical boxes. The second pass follows three rules:

- **Show the path.** Devices, workflows and target systems are drawn as one map, and data is seen moving along it. A fault colours the path it travels.
- **Show the reading.** A measured value comes with its history and its limit, on device pages and in alerts.
- **Show the run.** A workflow is a graph with branches; a run is a timeline of durations, with retries visible.

## Rules for all screens

- **The server decides.** Hide or disable controls the caller lacks permission for, but never treat that as protection. A `403` must still be handled.
- **Tenant context** comes from the selected organization and is shown in the sidebar at all times.
- **Environment badge** in the top bar is always visible. Production is red and labelled, so a change is never made there by mistake.
- **Status is never colour alone.** Every badge carries a word.
- **Secrets are write only.** A stored secret shows as "Stored", never as a masked copy of the value.
- **Errors** show the safe message, the error class when there is one, and the request id.
- **Every list** needs four states: loading (skeleton rows), empty (what this is and the action that fills it), error (message, request id, retry) and filled. Only the filled state is drawn so far.
- **Layout:** a narrow icon rail, content up to 1360 px; on narrow screens the rail moves to the bottom and columns stack.
- **Theme:** every colour is a token with a light and a dark value. Do not hard-code colours.

## Screens

| Screen | Mockup route | Permission | API calls |
|---|---|---|---|
| Landing | `#/` | none, public | none; its demo is simulated in the page |
| Overview | `#/overview` | `organization.view` | connections of the environment; live values, runs and alerts (**not designed in the API**) |
| Device | `#/device` | `device.view` | device, registers and reading history (**not designed in the API**, M4) |
| Workflow designer | `#/workflow` | `integration.design`, `integration.test` | `POST /workflows/{id}/versions`, `POST /workflows/{id}/test`, `POST /deployments` |
| Runs | `#/runs` | not decided, see below | `GET /executions`, `GET /executions/{run}` |
| Alerts | `#/alerts` | not decided, see below | `GET /alerts`, `POST /alerts/{id}/acknowledge`, `POST /alerts/{id}/resolve` |
| Connections and new connection | `#/connections` | `connection.view`, `connection.create`, `connection.test`, `secret.manage` | `GET /organizations/{org}/connectors`, `.../environments/{env}/connections`, `.../connections/test` |

Sign-in has no screen of its own any more: the landing page's button redirects to the identity provider, then `GET /me`. With no memberships, show a "you are not in an organization yet" state with the choice to create one.

## Behaviour that the picture does not show

**New connection.** The form fields come from the connector manifest (05), not from hand-written screens. "Test connection" sends the unsaved settings and stores nothing. The mockup lists test steps with their durations; the API answers with one result, class and latency, so the first build shows that.

**Workflow designer.** Editing creates a draft version; the running version does not change. "Request deployment" asks for approval when the target is production. Leaving with unsaved changes asks first. Steps can be moved; adding and wiring steps comes with the workflow engine (M5).

**Runs.** Input and output are shown after redaction by the server. The client never receives the redacted values. The wait of a condition (60 s here) is named, not drawn to scale.

**Alerts.** Acknowledge and resolve are audited. A resolved alert has no actions.

**Landing.** It says only what the platform does or is designed to do, and that development is early. The demo is labelled as simulated data.

## Gaps found while drawing

1. 07 says executions are read with `workflow.execute` or a "read scope" and alerts are handled with an "operator scope", but the catalogue in 04 and the `authz` crate has neither scope. Both need to be defined first, in one place.
2. The overview needs live values, recent runs and open alerts; the device page needs a history of readings; the connections list draws the last tests. 07 has no call for any of these, and 06 has no store for readings or test history.

## Not designed yet

Member and role management, audit log, device registry and register mapping, workflow list, notification channel setup in the new design, settings, and the loading, empty and error states.
