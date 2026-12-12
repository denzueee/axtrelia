/** The screens together, against a stand-in API. */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, describe, expect, test, vi } from "vitest";

import { App } from "./App.tsx";
import { ApiError } from "./lib/api.ts";
import type { Auth } from "./lib/auth.ts";
import { ServicesContext } from "./services.ts";
import { type FakeData, discord, fakeApi, modbus, rest, seeded } from "./testing.ts";

afterEach(cleanup);

const BASE = "/o/org_1/p/prj_1/e/env_1/connections";
const API = "/organizations/org_1/projects/prj_1/environments/env_1/connections";

const signedIn: Auth = {
  token: async () => "token",
  signIn: async () => {},
  completeSignIn: async () => "/",
  signOut: async () => {},
};

const stored: FakeData["connections"][number] = {
  id: "conn_1",
  environment: "env_1",
  environment_id: "env_1",
  connector_id: "rest",
  connector_version: "0.1.0",
  name: "Service desk",
  config: { base_url: "https://desk.example.com", auth_type: "bearer", health_path: "/" },
  writes: false,
  credentials: [{ name: "token", version: 1, updated_at: null }],
};

function Where() {
  return <output data-testid="path">{useLocation().pathname}</output>;
}

const path = () => screen.getByTestId("path").textContent;

function open(at: string, data: Partial<FakeData> = seeded(), auth: Auth = signedIn) {
  const api = fakeApi(data);
  render(
    <ServicesContext.Provider value={{ api, auth }}>
      <MemoryRouter initialEntries={[at]}>
        <App />
        <Where />
      </MemoryRouter>
    </ServicesContext.Provider>,
  );
  const writes = () => api.calls.filter((call) => call.method !== "GET");
  return { api, writes, user: userEvent.setup() };
}

const button = (name: string | RegExp) => screen.findByRole("button", { name });
const input = (label: string | RegExp) => screen.findByLabelText(label);

describe("getting in", () => {
  test("someone signed out is asked to sign in and comes back to the same place", async () => {
    const signIn = vi.fn(async () => {});
    const auth = { ...signedIn, token: async () => null, signIn };
    const { user, api } = open(BASE, seeded(), auth);

    await user.click(await button("Continue to sign in"));

    expect(signIn).toHaveBeenCalledWith(BASE);
    expect(api.calls).toHaveLength(0);
  });

  test("a first sign-in sets up a project and lands in staging", async () => {
    const { user, api } = open("/", {});

    await user.type(await input("Organization name"), "Demo Industries");
    await user.type(await input("First workspace"), "Plant North");
    await user.type(await input("First project"), "Cooling loop");
    await user.click(await button("Create"));

    await screen.findByText("No connections in Staging yet");
    expect(path()).toBe(BASE);
    expect(api.data.environments.map((e) => e.name)).toEqual(["Staging", "Production"]);
  });

  test("the start page leads to the staging environment, not to production", async () => {
    const data = seeded();
    data.environments!.reverse();
    open("/", data);
    await waitFor(() => expect(path()).toBe(BASE));
  });

  test("a project that is not visible is not found", async () => {
    open("/o/org_1/p/prj_9/e/env_1/connections");
    await screen.findByText(/does not exist, or you cannot see it/);
  });
});

describe("the list of connections", () => {
  const data = () => ({ ...seeded(), connections: [stored] });

  test("says what failed when a test fails", async () => {
    const { user, api, writes } = open(BASE, data());
    api.answerTests({ ok: false, error_class: "authentication", message: "Refused.", status: 401 });

    await user.click(await button("Test"));

    await screen.findByText("Refused. (authentication, status 401)");
    expect(writes()).toEqual([{ method: "POST", path: `${API}/conn_1/test`, body: undefined }]);
  });

  test("deletes only after a second press", async () => {
    const { user, writes } = open(BASE, data());

    await user.click(await button("Delete"));
    expect(writes()).toHaveLength(0);
    await user.click(await button("Delete it"));

    await screen.findByText("No connections in Staging yet");
    expect(writes()).toEqual([{ method: "DELETE", path: `${API}/conn_1`, body: undefined }]);
  });

  test("shows each environment its own connections", async () => {
    const { user } = open(BASE, data());
    await screen.findByRole("listitem", { name: "Service desk" });

    await user.selectOptions(await input("Environment"), "env_2");

    await screen.findByText("No connections in Production yet");
  });

  test("shows a refusal of the server with its request id, and can try again", async () => {
    const api = fakeApi(seeded());
    api.failNext(
      "GET",
      "/connections",
      new ApiError(403, "PERMISSION_DENIED", "You may not do this.", [], "req_42"),
    );
    render(
      <ServicesContext.Provider value={{ api, auth: signedIn }}>
        <MemoryRouter initialEntries={[BASE]}>
          <App />
        </MemoryRouter>
      </ServicesContext.Provider>,
    );
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("You may not do this.")).toBeTruthy();
    expect(within(alert).getByText("req_42")).toBeTruthy();

    await userEvent.setup().click(within(alert).getByRole("button", { name: "Try again" }));
    await screen.findByText("No connections in Staging yet");
  });
});

describe("a new connection", () => {
  const fill = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.type(await input(/^Name/), "Ticketing");
    await user.type(await input(/^Base URL/), "https://desk.example.com");
    await user.selectOptions(await input("Authentication"), "bearer");
    await user.type(await input("Token"), "s3cret");
  };

  test("shows only the fields the chosen authentication uses", async () => {
    const { user } = open(`${BASE}/new`);
    await input(/^Base URL/);
    expect(screen.queryByLabelText("Token")).toBeNull();

    await user.selectOptions(await input("Authentication"), "basic");

    expect(await input("User name")).toBeTruthy();
    expect((await input("Password")).getAttribute("type")).toBe("password");
    expect(screen.queryByLabelText("Token")).toBeNull();
  });

  test("tests what is typed without saving it, then saves it", async () => {
    const { user, writes } = open(`${BASE}/new`);
    await fill(user);

    await user.click(await button("Test connection"));
    await screen.findByText("The target answered in 12 ms.");
    const settings = {
      config: { base_url: "https://desk.example.com", auth_type: "bearer", health_path: "/" },
      credentials: { token: "s3cret" },
    };
    expect(writes()).toEqual([
      { method: "POST", path: `${API}/test`, body: { connector_id: "rest", ...settings } },
    ]);

    await user.click(await button("Save"));

    await screen.findByRole("listitem", { name: "Ticketing" });
    expect(writes()[1]).toEqual({
      method: "POST",
      path: API,
      body: { connector_id: "rest", name: "Ticketing", writes: false, ...settings },
    });
    expect(document.body.textContent).not.toContain("s3cret");
  });

  test("does not send a form with something missing", async () => {
    const { user, writes } = open(`${BASE}/new`);

    await user.click(await button("Save"));

    expect((await screen.findAllByText("Required.")).length).toBe(2);
    expect(writes()).toHaveLength(0);
  });

  test("puts what the server refuses on the field", async () => {
    const { user, api } = open(`${BASE}/new`);
    await fill(user);
    api.failNext(
      "POST",
      "/connections",
      new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some fields are not valid.",
        [{ field: "config/base_url", issue: "address_not_allowed" }],
        "req_1",
      ),
    );

    await user.click(await button("Save"));

    await screen.findByText("This address is not allowed.");
    expect((await input(/^Base URL/)).getAttribute("aria-invalid")).toBe("true");
    expect(path()).toBe(`${BASE}/new`);
  });
});

describe("changing a connection", () => {
  const data = () => ({ ...seeded(), connections: [stored] });
  const edit = `${BASE}/conn_1`;

  test("tests unchanged settings with what is stored", async () => {
    const { user, writes } = open(edit, data());
    await screen.findByText("Stored. Enter a new value to replace it.");

    await user.click(await button("Test connection"));

    await screen.findByText("The target answered in 12 ms.");
    expect(writes()).toEqual([{ method: "POST", path: `${API}/conn_1/test`, body: undefined }]);
  });

  test("never sends stored credentials to a new address", async () => {
    const { user, writes } = open(edit, data());
    const url = await input(/^Base URL/);
    await user.clear(url);
    await user.type(url, "https://elsewhere.example.com");

    await user.click(await button("Test connection"));
    await screen.findByText("Enter the credentials again when settings change.");
    await user.click(await button("Save"));

    expect(writes()).toHaveLength(0);
  });

  test("sends only what changed", async () => {
    const { user, writes } = open(edit, data());
    const name = await input(/^Name/);
    await user.clear(name);
    await user.type(name, "Help desk");

    await user.click(await button("Save"));

    await waitFor(() => expect(path()).toBe(BASE));
    expect(writes()).toEqual([
      { method: "PATCH", path: `${API}/conn_1`, body: { name: "Help desk" } },
    ]);
  });

  test("removes the stored credential when no authentication is chosen", async () => {
    const { user, writes } = open(edit, data());
    await user.selectOptions(await input("Authentication"), "none");

    await user.click(await button("Save"));

    await waitFor(() => expect(path()).toBe(BASE));
    expect(writes()[0]?.body).toEqual({
      config: { base_url: "https://desk.example.com", auth_type: "none", health_path: "/" },
      credentials: {},
    });
  });
});

describe("devices", () => {
  const DEVICES = "/o/org_1/p/prj_1/e/env_1/devices";
  const ENV = "/organizations/org_1/projects/prj_1/environments/env_1";

  const plc: FakeData["connections"][number] = {
    id: "conn_2",
    environment: "env_1",
    environment_id: "env_1",
    connector_id: "modbus-tcp",
    connector_version: "0.1.0",
    name: "Chiller PLC",
    config: { host: "10.0.0.5", port: 502, unit_id: 1 },
    writes: false,
    credentials: [],
  };
  const point = {
    id: "dpt_1",
    environment_id: "env_1",
    asset_id: "ast_1",
    connection_id: "conn_2",
    name: "Outlet temperature",
    unit: "°C",
    operation: "read_registers",
    input: { table: "holding", address: 100, count: 1, data_type: "i16" },
    value_path: "/values/0",
  };
  const data = (): Partial<FakeData> => ({
    ...seeded(),
    manifests: [rest, modbus],
    connections: [plc],
    assets: [
      { id: "ast_1", environment_id: "env_1", name: "Chiller 1", description: "North hall" },
    ],
    dataPoints: [point],
  });
  const failing = {
    ok: false,
    error_class: "timeout",
    message: "The device did not answer.",
    retryable: true,
    status: null,
    latency_ms: 3000,
    read_at: null,
  } as const;

  test("leads from the sidebar and starts empty", async () => {
    const { user } = open(BASE);
    await user.click(await screen.findByRole("link", { name: "Devices" }));
    await screen.findByText("No assets in Staging yet");
    expect(path()).toBe(DEVICES);
  });

  test("shows nothing as a value before a data point is read", async () => {
    open(DEVICES, data());
    await screen.findByRole("listitem", { name: "Chiller 1" });
    expect(screen.getByText("Not read yet")).toBeTruthy();
    expect(screen.getByText("Chiller PLC")).toBeTruthy();
  });

  test("reads one data point and shows the value with its unit", async () => {
    const { user, writes } = open(DEVICES, data());

    await user.click(await button("Read Outlet temperature"));

    await screen.findByText("42");
    expect(screen.getByText("°C")).toBeTruthy();
    expect(writes()).toEqual([
      { method: "POST", path: `${ENV}/data-points/dpt_1/read`, body: undefined },
    ]);
  });

  test("shows a dash, not a zero, when the reading has no value", async () => {
    const { user, api } = open(DEVICES, data());
    api.answerReadings({
      ok: true,
      value: null,
      output: {},
      output_omitted: false,
      latency_ms: 5,
      read_at: null,
    });

    await user.click(await button("Read Outlet temperature"));

    await screen.findByText("—", { selector: "strong" });
    expect(screen.queryByText("°C")).toBeNull();
  });

  test("says why a reading failed", async () => {
    const { user, api } = open(DEVICES, data());
    api.answerReadings(failing);

    await user.click(await button("Read Outlet temperature"));

    await screen.findByText(/The device did not answer\./);
    expect(screen.getByText("Failed")).toBeTruthy();
    expect(screen.getByText(/\(timeout\)/)).toBeTruthy();
  });

  test("says so when the request itself is refused", async () => {
    const { user, api } = open(DEVICES, data());
    api.failNext(
      "POST",
      "/read",
      new ApiError(403, "PERMISSION_DENIED", "You may not do this.", [], "req_9"),
    );

    await user.click(await button("Read Outlet temperature"));

    await screen.findByText(/You may not do this\./);
  });

  test("reads every data point of an asset, one after the other", async () => {
    const two = data();
    two.dataPoints = [point, { ...point, id: "dpt_2", name: "Inlet temperature" }];
    const { user, writes } = open(DEVICES, two);

    await user.click(await button("Read all"));

    await waitFor(() => expect(screen.getAllByText("42")).toHaveLength(2));
    expect(writes().map((call) => call.path)).toEqual([
      `${ENV}/data-points/dpt_1/read`,
      `${ENV}/data-points/dpt_2/read`,
    ]);
  });

  test("keeps the section when the environment changes", async () => {
    const { user } = open(DEVICES, data());
    await screen.findByRole("listitem", { name: "Chiller 1" });

    await user.selectOptions(await input("Environment"), "env_2");

    await screen.findByText("No assets in Production yet");
    expect(path()).toBe("/o/org_1/p/prj_1/e/env_2/devices");
  });

  test("creates an asset", async () => {
    const { user, writes } = open(`${DEVICES}/new`);
    await user.click(await button("Save"));
    await screen.findByText("Required.");
    expect(writes()).toHaveLength(0);

    await user.type(await input(/^Name/), "Boiler 2");
    await user.type(await input("Description"), "Basement");
    await user.click(await button("Save"));

    await screen.findByRole("listitem", { name: "Boiler 2" });
    expect(path()).toBe(DEVICES);
    expect(writes()).toEqual([
      {
        method: "POST",
        path: `${ENV}/assets`,
        body: { name: "Boiler 2", description: "Basement" },
      },
    ]);
  });

  test("changes an asset", async () => {
    const { user, writes } = open(`${DEVICES}/ast_1`, data());
    const name = await input(/^Name/);
    await user.clear(name);
    await user.type(name, "Chiller 1A");

    await user.click(await button("Save"));

    await screen.findByRole("listitem", { name: "Chiller 1A" });
    expect(writes()[0]).toEqual({
      method: "PATCH",
      path: `${ENV}/assets/ast_1`,
      body: { name: "Chiller 1A", description: "North hall" },
    });
  });

  test("creates a data point from the fields of the operation", async () => {
    const { user, writes } = open(`${DEVICES}/ast_1/points/new`, data());
    await user.type(await input(/^Name/), "Pressure");
    await user.type(await input("Unit"), "bar");
    await user.selectOptions(await input(/^Connection/), "conn_2");

    await user.selectOptions(await input(/^Table/), "input");
    await user.type(await input(/^Address/), "7");
    await user.type(await input(/^Count/), "1");
    await user.selectOptions(await input("Data type"), "u16");
    expect(((await input("Value in the reading")) as HTMLInputElement).value).toBe("/values/0");
    await user.click(await button("Save"));

    await screen.findByRole("listitem", { name: "Chiller 1" });
    expect(writes()).toEqual([
      {
        method: "POST",
        path: `${ENV}/data-points`,
        body: {
          name: "Pressure",
          unit: "bar",
          operation: "read_registers",
          input: { table: "input", address: 7, count: 1, data_type: "u16" },
          value_path: "/values/0",
          asset_id: "ast_1",
          connection_id: "conn_2",
        },
      },
    ]);
  });

  test("does not send a data point with something missing", async () => {
    const { user, writes } = open(`${DEVICES}/ast_1/points/new`, data());
    await user.selectOptions(await input(/^Connection/), "conn_2");

    await user.click(await button("Save"));

    expect((await screen.findAllByText("Required.")).length).toBe(4);
    expect(writes()).toHaveLength(0);
  });

  test("puts a refusal of the input where the person can read it", async () => {
    const { user, api } = open(`${DEVICES}/ast_1/points/new`, data());
    await user.type(await input(/^Name/), "Pressure");
    await user.selectOptions(await input(/^Connection/), "conn_2");
    await user.selectOptions(await input(/^Table/), "holding");
    await user.type(await input(/^Address/), "7");
    await user.type(await input(/^Count/), "999");
    api.failNext(
      "POST",
      "/data-points",
      new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some fields are not valid.",
        [{ field: "input", issue: "does_not_match_the_operation" }],
        "req_1",
      ),
    );

    await user.click(await button("Save"));

    await screen.findByText("These values do not fit the operation. Check the ranges.");
    expect(path()).toBe(`${DEVICES}/ast_1/points/new`);
  });

  test("shows a data point as it is stored, and keeps its connection", async () => {
    const { user, writes } = open(`${DEVICES}/ast_1/points/dpt_1`, data());

    expect(((await input(/^Connection/)) as HTMLSelectElement).disabled).toBe(true);
    expect(((await input(/^Address/)) as HTMLInputElement).value).toBe("100");
    await user.clear(await input("Unit"));
    await user.type(await input("Unit"), "K");
    await user.click(await button("Save"));

    await screen.findByRole("listitem", { name: "Chiller 1" });
    expect(writes()[0]).toEqual({
      method: "PATCH",
      path: `${ENV}/data-points/dpt_1`,
      body: {
        name: "Outlet temperature",
        unit: "K",
        operation: "read_registers",
        input: point.input,
        value_path: "/values/0",
      },
    });
  });

  test("removes a data point and an asset only after a second press", async () => {
    const { user, writes } = open(DEVICES, data());

    await user.click(await button("Remove Outlet temperature"));
    expect(writes()).toHaveLength(0);
    await user.click(await button("Delete Outlet temperature"));
    await screen.findByText("No data points yet.");

    await user.click(await button("Delete Chiller 1"));
    expect(writes()).toHaveLength(1);
    await user.click(await button("Delete it"));
    await screen.findByText("No assets in Staging yet");
    expect(writes().map((call) => call.method)).toEqual(["DELETE", "DELETE"]);
  });

  test("a connection that data points still use cannot be deleted", async () => {
    const { user, api } = open(BASE, data());
    api.failNext(
      "DELETE",
      "/conn_2",
      new ApiError(409, "CONFLICT", "data points still read through it", [], "req_2"),
    );

    await user.click(await button("Delete"));
    await user.click(await button("Delete it"));

    await screen.findByText("data points still read through it");
    expect(screen.getByRole("listitem", { name: "Chiller PLC" })).toBeTruthy();
  });
});

describe("workflows and runs", () => {
  const WORKFLOWS = "/o/org_1/p/prj_1/e/env_1/workflows";
  const RUNS = "/o/org_1/p/prj_1/e/env_1/runs";
  const PROJECT = "/organizations/org_1/projects/prj_1";
  const ENV = `${PROJECT}/environments/env_1`;

  const alarm = {
    id: "wfl_1",
    project_id: "prj_1",
    project: "prj_1",
    name: "Too hot",
    description: "Tell the service desk",
    definition: {
      start: "read",
      nodes: {
        read: { type: "read_point", asset: "Chiller 1", data_point: "Supply", next: "check" },
        check: {
          type: "condition",
          left: { $ref: "/read/value" },
          op: "gt",
          right: { $ref: "/input/limit" },
          then: "tell",
        },
        tell: {
          type: "call",
          connection: "Service desk",
          operation: "send",
          input: { method: "POST", path: "/tickets" },
        },
      },
    },
  } satisfies FakeData["workflows"][number];
  const data = (): Partial<FakeData> => ({ ...seeded(), workflows: [alarm] });

  test("leads from the sidebar and starts empty", async () => {
    const { user } = open(BASE);
    await user.click(await screen.findByRole("link", { name: "Workflows" }));
    await screen.findByText("No workflows yet");
    expect(path()).toBe(WORKFLOWS);
    await user.click(screen.getByRole("link", { name: "Runs" }));
    await screen.findByText("No runs in Staging yet");
  });

  test("shows a workflow as the steps a run takes, in order", async () => {
    open(WORKFLOWS, data());
    const flow = await screen.findByRole("list", { name: "Steps of Too hot" });
    const ids = within(flow)
      .getAllByRole("listitem")
      .map((item) => item.querySelector("strong")?.textContent);
    expect(ids).toEqual(["read", "check", "tell"]);
    expect(within(flow).getByText("Chiller 1 / Supply")).toBeTruthy();
    expect(within(flow).getByText("/read/value gt /input/limit")).toBeTruthy();
    expect(within(flow).getByText("Ends here")).toBeTruthy();
  });

  test("starts a run with its input and lands on the run", async () => {
    const { user, writes } = open(WORKFLOWS, data());

    await user.click(await button("Run in Staging"));
    fireEvent.change(await input(/Input for this run/), { target: { value: '{"limit": 30}' } });
    await user.click(await button("Start run"));

    await waitFor(() => expect(path()).toBe(`${RUNS}/exe_1`));
    await screen.findByRole("heading", { name: "Too hot" });
    expect(writes()).toEqual([
      { method: "POST", path: `${ENV}/workflows/wfl_1/run`, body: { input: { limit: 30 } } },
    ]);
    const steps = await screen.findByRole("region", { name: "Steps" });
    expect(within(steps).getAllByText("Succeeded")).toHaveLength(3);
    expect(within(steps).getByText("Output of read")).toBeTruthy();
  });

  test("refuses an input that is not a JSON object before asking the server", async () => {
    const { user, writes } = open(WORKFLOWS, data());
    await user.click(await button("Run in Staging"));

    fireEvent.change(await input(/Input for this run/), { target: { value: "[1, 2]" } });
    await user.click(await button("Start run"));
    await screen.findByText("Must be a JSON object.");
    fireEvent.change(await input(/Input for this run/), { target: { value: "{nope" } });
    await user.click(await button("Start run"));
    await screen.findByText("This is not valid JSON.");

    expect(writes()).toHaveLength(0);
  });

  test("shows why a run failed, and which step", async () => {
    const { user, api } = open(WORKFLOWS, data());
    api.answerRuns("failed");

    await user.click(await button("Run in Staging"));
    await user.click(await button("Start run"));

    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("the connection does not allow writes")).toBeTruthy();
    expect(within(alert).getByText("authorization")).toBeTruthy();
    const steps = await screen.findByRole("region", { name: "Steps" });
    expect(within(steps).getByText("Failed")).toBeTruthy();
  });

  test("lists runs with their state and keeps the section across environments", async () => {
    const { user, api } = open(WORKFLOWS, data());
    await user.click(await button("Run in Staging"));
    await user.click(await button("Start run"));
    await screen.findByRole("region", { name: "Steps" });
    expect(api.data.executions).toHaveLength(1);

    await user.click(screen.getByRole("link", { name: "Runs" }));
    const row = (await screen.findByRole("row", { name: /Too hot/ })) as HTMLElement;
    expect(within(row).getByText("Succeeded")).toBeTruthy();

    await user.selectOptions(await input("Environment"), "env_2");
    await screen.findByText("No runs in Production yet");
    expect(path()).toBe("/o/org_1/p/prj_1/e/env_2/runs");
  });

  test("a run that is still going is asked about again", async () => {
    const { user, api } = open(WORKFLOWS, data());
    api.answerRuns("running");
    await user.click(await button("Run in Staging"));
    await user.click(await button("Start run"));
    const steps = await screen.findByRole("region", { name: "Steps" });
    expect(within(steps).getAllByText("Running").length).toBeGreaterThan(0);

    api.data.executions[0]!.status = "succeeded";
    api.data.executions[0]!.steps.forEach((s) => (s.status = "succeeded"));
    await waitFor(
      () =>
        expect(
          within(screen.getByRole("region", { name: "Steps" })).queryByText("Running"),
        ).toBeNull(),
      { timeout: 3000 },
    );
  });

  test("creates a workflow from the starter and shows its flow while you edit", async () => {
    const { user, writes } = open(`${WORKFLOWS}/new`);
    await user.type(await input(/^Name/), "Too hot");
    await user.click(screen.getByRole("tab", { name: "JSON" }));
    expect(screen.getByRole("list", { name: "Flow of this definition" })).toBeTruthy();

    await user.click(await button("Save"));

    await screen.findByText("No workflows yet", {}, { timeout: 100 }).catch(() => undefined);
    await waitFor(() => expect(path()).toBe(WORKFLOWS));
    expect(writes()).toHaveLength(1);
    expect(writes()[0]).toMatchObject({ method: "POST", path: `${PROJECT}/workflows` });
    await screen.findByRole("listitem", { name: "Too hot" });
  });

  test("puts the server's reasons on the places they concern", async () => {
    const { user, api, writes } = open(`${WORKFLOWS}/new`);
    api.failNext(
      "POST",
      "/workflows",
      new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some values are not valid.",
        [
          { field: "definition/nodes/check/then", issue: "no_such_node" },
          { field: "definition/nodes/tell/input", issue: "idempotency_key_is_set_by_the_engine" },
          { field: "name", issue: "required" },
        ],
        "req_9",
      ),
    );
    await user.type(await input(/^Name/), "x");
    await user.click(await button("Save"));

    const alert = await screen.findByText("This workflow cannot run yet:");
    const box = alert.parentElement as HTMLElement;
    expect(within(box).getByText("check › then: Goes to a node that is not defined.")).toBeTruthy();
    expect(within(box).getByText(/tell › input: Leave the idempotency key out/)).toBeTruthy();
    expect(screen.getByText("Required.")).toBeTruthy();
    expect(path()).toBe(`${WORKFLOWS}/new`);
    expect(writes()).toHaveLength(1);
  });

  test("does not send a definition that is not JSON", async () => {
    const { user, writes } = open(`${WORKFLOWS}/new`);
    await user.type(await input(/^Name/), "x");
    await user.click(screen.getByRole("tab", { name: "JSON" }));
    fireEvent.change(await input(/^Definition/), { target: { value: "{ nope" } });
    expect(screen.getByText("The flow shows once the JSON is valid.")).toBeTruthy();

    await user.click(await button("Save"));

    await screen.findByText("This is not valid JSON.");
    expect(writes()).toHaveLength(0);
  });

  test("edits a workflow and deletes it only after a second press", async () => {
    const { user, writes } = open(`${WORKFLOWS}/wfl_1`, data());
    const description = await input(/^Description/);
    await user.clear(description);
    await user.type(description, "Page someone");
    await user.click(await button("Save"));
    await screen.findByRole("listitem", { name: "Too hot" });
    expect(writes()[0]).toMatchObject({
      method: "PATCH",
      path: `${PROJECT}/workflows/wfl_1`,
      body: { name: "Too hot", description: "Page someone" },
    });

    await user.click(await button("Delete Too hot"));
    expect(writes()).toHaveLength(1);
    await user.click(await button("Delete it"));
    await screen.findByText("No workflows yet");
    expect(writes().map((call) => call.method)).toEqual(["PATCH", "DELETE"]);
  });
});

describe("notifications", () => {
  const NOTIFICATIONS = "/o/org_1/p/prj_1/e/env_1/notifications";
  const ENV = "/organizations/org_1/projects/prj_1/environments/env_1";
  const WEBHOOK = "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwx";

  const alerts: FakeData["connections"][number] = {
    id: "conn_5",
    environment: "env_1",
    environment_id: "env_1",
    connector_id: "discord",
    connector_version: "0.1.0",
    name: "Alerts",
    config: { username: "Plant" },
    writes: false,
    credentials: [{ name: "webhook_url", version: 1, updated_at: null }],
  };
  const sent: FakeData["deliveries"][number] = {
    id: "dlv_1",
    environment: "env_1",
    connection_id: "conn_5",
    execution_id: "exe_7",
    node: "tell",
    kind: "workflow",
    text: "Supply 24.5 degC is above 20",
    state: "sent",
    attempt: 1,
    message_id: "m_1",
    error: null,
    created_at: "2026-01-01T00:00:00Z",
    updated_at: "2026-01-01T00:00:01Z",
  };
  const data = (): Partial<FakeData> => ({
    ...seeded(),
    manifests: [rest, discord],
    connections: [stored, alerts],
    deliveries: [sent],
  });

  test("leads from the sidebar and starts empty", async () => {
    const { user } = open(BASE, { ...seeded(), manifests: [rest, discord] });
    await user.click(await screen.findByRole("link", { name: "Notifications" }));
    await screen.findByText("No channels in Staging yet");
    await screen.findByText("Nothing has been sent in Staging yet.");
    expect(path()).toBe(NOTIFICATIONS);
  });

  test("shows a channel here and not among the connections, and keeps the section", async () => {
    const { user } = open(BASE, data());
    await screen.findByRole("listitem", { name: "Service desk" });
    expect(screen.queryByRole("listitem", { name: "Alerts" })).toBeNull();

    await user.click(screen.getByRole("link", { name: "Notifications" }));
    await screen.findByRole("listitem", { name: "Alerts" });
    expect(screen.queryByRole("listitem", { name: "Service desk" })).toBeNull();

    await user.selectOptions(screen.getByLabelText("Environment"), "env_2");
    expect(path()).toBe("/o/org_1/p/prj_1/e/env_2/notifications");
  });

  test("lists what was sent, with the run that sent it", async () => {
    open(NOTIFICATIONS, {
      ...data(),
      deliveries: [
        { ...sent, id: "dlv_2", execution_id: null, node: null, kind: "test", text: "Hello" },
        {
          ...sent,
          id: "dlv_3",
          state: "failed",
          error: { class: "rate_limited", message: "Discord asks to slow down" },
        },
        sent,
      ],
    });
    const table = await screen.findByRole("table", { name: "Messages sent in Staging" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(3);
    expect(within(rows[0]!).getByText("Sent")).toBeTruthy();
    expect(within(rows[0]!).getByText("A test")).toBeTruthy();
    expect(within(rows[1]!).getByText("Not sent")).toBeTruthy();
    expect(within(rows[1]!).getByText(/Discord asks to slow down/)).toBeTruthy();
    const link = within(rows[2]!).getByRole("link", { name: "A run, step tell" });
    expect(link.getAttribute("href")).toBe("/o/org_1/p/prj_1/e/env_1/runs/exe_7");
  });

  test("still shows the channels to someone who may not read the record", async () => {
    const { api } = open(NOTIFICATIONS, data());
    api.failNext(
      "GET",
      "/deliveries",
      new ApiError(403, "FORBIDDEN", "You may not do that.", [], "req_8"),
    );

    await screen.findByRole("listitem", { name: "Alerts" });
    expect(screen.queryByText("Recent messages")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  test("sends a test message and shows it in the record", async () => {
    const { user, writes } = open(NOTIFICATIONS, data());

    await user.click(await button("Send a test message"));

    await screen.findByText("The provider took the message.");
    expect(writes()).toEqual([
      { method: "POST", path: `${ENV}/notifications/test`, body: { channel: "conn_5" } },
    ]);
    await screen.findByText("A test");
  });

  test("says why the provider did not take a test message", async () => {
    const { user, api } = open(NOTIFICATIONS, data());
    api.answerMessages({
      class: "authentication",
      message: "Discord does not accept this webhook",
    });

    await user.click(await button("Send a test message"));

    await screen.findByText("Discord does not accept this webhook", { selector: "span" });
    expect(screen.getAllByText("Not sent").length).toBeGreaterThan(0);
  });

  test("asks to wait when a channel was tried a moment ago", async () => {
    const { user, api } = open(NOTIFICATIONS, data());
    api.failNext(
      "POST",
      "/notifications/test",
      new ApiError(429, "RATE_LIMITED", "Too many requests. Try again in a moment.", [], "req_9"),
    );

    await user.click(await button("Send a test message"));

    await screen.findByText("Too many requests. Try again in a moment.");
  });

  test("adds a channel from the form of its provider, which needs no write permission", async () => {
    const { user, writes } = open(`${NOTIFICATIONS}/new`, {
      ...seeded(),
      manifests: [rest, discord],
    });

    expect(await screen.findByRole("radio", { name: /Discord/ })).toBeTruthy();
    expect(screen.queryByRole("radio", { name: /REST/ })).toBeNull();
    expect(screen.queryByLabelText("Allow writes")).toBeNull();
    await user.type(await input(/^Name \(required\)/), "Alerts");
    const url = await input(/^Channel webhook URL/);
    expect(url.getAttribute("type")).toBe("password");
    await user.type(url, WEBHOOK);
    await user.click(await button("Save"));

    await screen.findByText("Where Cooling loop sends messages from Staging");
    expect(path()).toBe(NOTIFICATIONS);
    expect(writes()[0]).toMatchObject({
      method: "POST",
      path: `${ENV}/connections`,
      body: {
        connector_id: "discord",
        name: "Alerts",
        writes: false,
        credentials: { webhook_url: WEBHOOK },
      },
    });
    await screen.findByRole("listitem", { name: "Alerts" });
    expect(document.body.textContent).not.toContain("abcdefghijklmnopqrstuvwx");
  });

  test("changes and deletes a channel, going back to notifications", async () => {
    const { user, writes } = open(NOTIFICATIONS, data());
    await user.click(await screen.findByRole("link", { name: "Edit" }));
    const name = await input(/^Name \(required\)/);
    await user.clear(name);
    await user.type(name, "On call");
    await user.click(await button("Save"));
    await screen.findByRole("listitem", { name: "On call" });
    expect(path()).toBe(NOTIFICATIONS);
    expect(writes()[0]).toMatchObject({
      method: "PATCH",
      path: `${ENV}/connections/conn_5`,
      body: { name: "On call" },
    });

    await user.click(await button("Delete"));
    expect(writes()).toHaveLength(1);
    await user.click(await button("Delete it"));
    await screen.findByText("No channels in Staging yet");
  });

  test("shows a notify node in the flow of a workflow", async () => {
    open("/o/org_1/p/prj_1/e/env_1/workflows", {
      ...seeded(),
      workflows: [
        {
          id: "wfl_9",
          project_id: "prj_1",
          project: "prj_1",
          name: "Tell ops",
          description: "",
          definition: {
            start: "tell",
            nodes: {
              tell: { type: "notify", channel: "Alerts", text: "Too hot: {{/input/limit}}" },
            },
          },
        },
      ],
    });
    const flow = await screen.findByRole("list", { name: "Steps of Tell ops" });
    expect(within(flow).getByText("Notify")).toBeTruthy();
    expect(within(flow).getByText("Alerts · Too hot: {{/input/limit}}")).toBeTruthy();
  });
});

describe("deployments", () => {
  const STAGING = "/o/org_1/p/prj_1/e/env_1/deployments";
  const LIVE = "/o/org_1/p/prj_1/e/env_2/deployments";
  const PROJECT = "/organizations/org_1/projects/prj_1";
  const definition = {
    start: "only",
    nodes: { only: { type: "map", output: { says: "hi" } } },
  } as const;
  const alarm = {
    id: "wfl_1",
    project_id: "prj_1",
    project: "prj_1",
    name: "Too hot",
    description: "",
    definition,
  } satisfies FakeData["workflows"][number];
  const kept = (number: number): FakeData["versions"][number] => ({
    id: `ver_${number}`,
    workflow_id: "wfl_1",
    project: "prj_1",
    number,
    definition,
    note: number === 1 ? "first" : "",
    created_by: "usr_1",
    created_at: "2026-01-01T00:00:00Z",
  });
  const data = (versions = 0): Partial<FakeData> => ({
    ...seeded(),
    workflows: [alarm],
    versions: Array.from({ length: versions }, (_, i) => kept(i + 1)),
  });
  const card = async () => within(await screen.findByRole("listitem", { name: "Too hot" }));

  test("leads from the sidebar and starts empty", async () => {
    const { user } = open(BASE);
    await user.click(await screen.findByRole("link", { name: "Deployments" }));
    await screen.findByText("No workflows yet");
    expect(path()).toBe(STAGING);
  });

  test("keeps the draft as a version, with a note", async () => {
    const { user, writes } = open(STAGING, data());
    const here = await card();
    expect(here.getByText("No version yet. Keep the draft as one to deploy it.")).toBeTruthy();

    await user.click(here.getByRole("button", { name: "Keep the draft as a version" }));
    await user.type(here.getByLabelText("What changed (optional)"), "  after the shutdown ");
    await user.click(here.getByRole("button", { name: "Keep this version" }));

    await waitFor(() =>
      expect(here.getByRole("row", { name: /1 after the shutdown/ })).toBeTruthy(),
    );
    expect(writes()).toEqual([
      {
        method: "POST",
        path: `${PROJECT}/workflows/wfl_1/versions`,
        body: { note: "after the shutdown" },
      },
    ]);
  });

  test("outside production a deployment is live at once and a run says which version it used", async () => {
    const { user, writes } = open(STAGING, data(2));
    const here = await card();
    expect(here.getByText("No version is deployed, so Staging runs the draft.")).toBeTruthy();

    await user.click(here.getByRole("button", { name: "Deploy version 1 to Staging" }));
    await waitFor(() => expect(here.getByText("Live: version 1")).toBeTruthy());
    await user.click(here.getByRole("button", { name: "Deploy version 2 to Staging" }));
    await waitFor(() => expect(here.getByText("Live: version 2")).toBeTruthy());
    expect(here.getByText("Replaced")).toBeTruthy();
    expect(writes().map((w) => w.body)).toEqual([
      { workflow: "wfl_1", version: 1 },
      { workflow: "wfl_1", version: 2 },
    ]);

    await user.click(await screen.findByRole("link", { name: "Workflows" }));
    await user.click(await button("Run in Staging"));
    await user.click(await button("Start run"));
    await screen.findByRole("heading", { name: "Too hot" });
    expect(await screen.findByText("Version 2")).toBeTruthy();
  });

  test("a run of the draft says so", async () => {
    const { user } = open("/o/org_1/p/prj_1/e/env_1/workflows", data());
    await user.click(await button("Run in Staging"));
    await user.click(await button("Start run"));
    await screen.findByRole("heading", { name: "Too hot" });
    expect(await screen.findByText("Draft")).toBeTruthy();
  });

  test("in production a version waits for someone else, and the person who asked cannot approve", async () => {
    const { user } = open(LIVE, data(1));
    const here = await card();
    expect(here.getByText("Nothing runs in Production until a version is approved.")).toBeTruthy();

    await user.click(here.getByRole("button", { name: "Ask to deploy version 1 to Production" }));
    await here.findByText("Version 1 waits for approval.");
    expect(here.getByText("Not deployed")).toBeTruthy();
    // One request waits at a time, so the others cannot be asked for meanwhile.
    expect(
      (
        here.getByRole("button", {
          name: "Ask to deploy version 1 to Production",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(true);

    await user.click(here.getByRole("button", { name: "Approve version 1" }));
    await here.findByText("Someone else has to approve this.");
    expect(here.getByText("Not deployed")).toBeTruthy();
  });

  test("someone else approves, and the version is live", async () => {
    const { user, api } = open(LIVE, data(1));
    api.requestsFrom("usr_2");
    const here = await card();
    await user.click(here.getByRole("button", { name: "Ask to deploy version 1 to Production" }));
    await user.click(await here.findByRole("button", { name: "Approve version 1" }));
    await here.findByText("Live: version 1");
    expect(here.getByText("Version 1 runs in Production.")).toBeTruthy();
    expect(here.queryByText("Version 1 waits for approval.")).toBeNull();
  });

  test("a rejection keeps its reason in the history", async () => {
    const { user, api, writes } = open(LIVE, data(1));
    api.requestsFrom("usr_2");
    const here = await card();
    await user.click(here.getByRole("button", { name: "Ask to deploy version 1 to Production" }));
    await user.type(
      await here.findByLabelText("Reason, when rejecting"),
      "not before the shutdown",
    );
    await user.click(here.getByRole("button", { name: "Reject" }));

    await here.findByText("Rejected");
    expect(here.getByText(/not before the shutdown/)).toBeTruthy();
    expect(writes().at(-1)).toMatchObject({ body: { note: "not before the shutdown" } });
    // After a rejection the version can be asked for again.
    expect(
      here.getByRole("button", { name: "Ask to deploy version 1 to Production" }),
    ).toBeTruthy();
  });

  test("rolls back to the version before, which is a new entry in the history", async () => {
    const { user } = open(STAGING, data(2));
    const here = await card();
    await user.click(here.getByRole("button", { name: "Deploy version 1 to Staging" }));
    await here.findByText("Live: version 1");
    await user.click(here.getByRole("button", { name: "Deploy version 2 to Staging" }));
    await here.findByText("Live: version 2");

    await user.click(here.getByRole("button", { name: "Roll back to the version before" }));
    await here.findByText("Live: version 1");
    expect(here.getByText("Version 1 (rollback)")).toBeTruthy();
    expect(here.getByText("Rolled back")).toBeTruthy();
  });

  test("says why a rollback cannot happen", async () => {
    const { user } = open(STAGING, data(1));
    const here = await card();
    await user.click(here.getByRole("button", { name: "Deploy version 1 to Staging" }));
    await here.findByText("Live: version 1");
    await user.click(here.getByRole("button", { name: "Roll back to the version before" }));
    await here.findByText("There is no earlier version to go back to.");
  });

  test("a workflow that was never approved does not run in production", async () => {
    const { user } = open("/o/org_1/p/prj_1/e/env_2/workflows", data(1));
    await user.click(await button("Run in Production"));
    await user.click(await button("Start run"));
    await screen.findByText("This workflow is not deployed to this environment.");
    expect(path()).toBe("/o/org_1/p/prj_1/e/env_2/workflows");
  });

  test("keeps the section when the environment changes", async () => {
    const { user } = open(STAGING, data());
    await screen.findByRole("heading", { name: "Deployments" });
    await user.selectOptions(await screen.findByLabelText("Environment"), "env_2");
    await waitFor(() => expect(path()).toBe(LIVE));
  });
});

describe("workflow designer", () => {
  const NEW = "/o/org_1/p/prj_1/e/env_1/workflows/new";
  const PROJECT = "/organizations/org_1/projects/prj_1";
  /** The button of one node: its kind, then its name. */
  const node = (id: string) => ({
    name: new RegExp(`^(Read|Decide|Shape|Call|Notify) ${id}(,|$)`),
  });
  const canvas = async () => within(await screen.findByRole("group", { name: "Workflow canvas" }));
  const saved = (writes: () => { body?: unknown }[]) =>
    (
      writes()[0]?.body as {
        definition: { start: string; nodes: Record<string, Record<string, unknown>> };
      }
    ).definition;

  test("draws the starter workflow, with where it starts", async () => {
    open(NEW);
    const nodes = await canvas();
    for (const id of ["read", "check", "tell"])
      expect(nodes.getByRole("button", { name: new RegExp(id) })).toBeTruthy();
    expect(within(nodes.getByRole("button", node("read"))).getByText("Start")).toBeTruthy();
    expect(nodes.getByText("Chiller 1 / Supply temperature")).toBeTruthy();
    expect(
      screen.getByText("Pick a node on the canvas to change what it does and where it goes next."),
    ).toBeTruthy();
  });

  test("changes the fields of a node and saves what was drawn", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "Too hot");
    await user.click((await canvas()).getByRole("button", node("read")));
    const panel = within(await screen.findByRole("complementary", { name: "Node read" }));
    await user.clear(panel.getByLabelText("Asset"));
    await user.type(panel.getByLabelText("Asset"), "Chiller 2");
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    expect(saved(writes).nodes.read).toMatchObject({
      asset: "Chiller 2",
      data_point: "Supply temperature",
    });
  });

  test("a decision is edited as a path, an operator and a value", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    await user.click((await canvas()).getByRole("button", node("check")));
    const panel = within(await screen.findByRole("complementary", { name: "Node check" }));
    await user.clear(panel.getByLabelText("With"));
    await user.type(panel.getByLabelText("With"), "25");
    await user.selectOptions(panel.getByLabelText("Operator"), "lte");
    await user.clear(panel.getByLabelText("Compare"));
    await user.type(panel.getByLabelText("Compare"), "/read/value");
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    expect(saved(writes).nodes.check).toMatchObject({
      left: { $ref: "/read/value" },
      op: "lte",
      right: 25,
      then: "tell",
    });
  });

  test("adds a node, connects it and saves", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    await user.click(await button("Add notify"));
    const panel = within(await screen.findByRole("complementary", { name: "Node notify" }));
    await user.type(panel.getByLabelText("Channel"), "Ops chat");
    fireEvent.change(panel.getByLabelText("Message"), {
      target: { value: "Too hot: {{/read/value}}" },
    });
    // The call node goes on to the new one.
    await user.click((await canvas()).getByRole("button", node("tell")));
    const tell = within(await screen.findByRole("complementary", { name: "Node tell" }));
    await user.selectOptions(tell.getByLabelText("Then go to"), "notify");
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    const { nodes } = saved(writes);
    expect(nodes.notify).toEqual({
      type: "notify",
      channel: "Ops chat",
      text: "Too hot: {{/read/value}}",
    });
    expect(nodes.tell).toMatchObject({ next: "notify" });
  });

  test("the first node of an empty workflow becomes its start", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    for (const id of ["read", "check", "tell"]) {
      await user.click((await canvas()).getByRole("button", node(id)));
      await user.click(await button("Delete node"));
      await user.click(await button("Delete the node"));
    }
    await screen.findByText("Nothing here yet.");
    await user.click(await button("Add read"));
    await user.click(await button("Save"));
    await waitFor(() => expect(writes()).toHaveLength(1));
    expect(saved(writes).start).toBe("read");
  });

  test("renames a node everywhere and refuses a name that is used", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    await user.click((await canvas()).getByRole("button", node("check")));
    const panel = within(await screen.findByRole("complementary", { name: "Node check" }));
    await user.clear(panel.getByLabelText("Name"));
    await user.type(panel.getByLabelText("Name"), "tell");
    await user.click(panel.getByRole("button", { name: "Rename" }));
    expect(panel.getByText("That name is already used.")).toBeTruthy();

    await user.clear(panel.getByLabelText("Name"));
    await user.type(panel.getByLabelText("Name"), "too_hot");
    await user.click(panel.getByRole("button", { name: "Rename" }));
    await screen.findByRole("complementary", { name: "Node too_hot" });
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    const { nodes } = saved(writes);
    expect(Object.keys(nodes)).toEqual(["read", "too_hot", "tell"]);
    expect(nodes.read).toMatchObject({ next: "too_hot" });
  });

  test("deletes a node only after a second press, and the ways into it go too", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    await user.click((await canvas()).getByRole("button", node("tell")));
    await user.click(await button("Delete node"));
    expect(screen.getByText("Delete tell?")).toBeTruthy();
    await user.click(await button("Keep it"));
    await user.click(await button("Delete node"));
    await user.click(await button("Delete the node"));
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    const { nodes } = saved(writes);
    expect(Object.keys(nodes)).toEqual(["read", "check"]);
    expect("then" in nodes.check!).toBe(false);
  });

  test("marks the nodes the server found a problem with", async () => {
    const { user, api } = open(NEW);
    api.failNext(
      "POST",
      "/workflows",
      new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some values are not valid.",
        [{ field: "definition/nodes/check/then", issue: "no_such_node" }],
        "req_9",
      ),
    );
    await user.type(await input(/^Name/), "x");
    await user.click(await button("Save"));
    const check = (await canvas()).getByRole("button", node("check"));
    expect(within(check).getByText("Needs attention")).toBeTruthy();
    expect((await canvas()).getAllByText("Needs attention")).toHaveLength(1);
  });

  test("takes the marks away once the workflow is edited", async () => {
    const { user, api } = open(NEW);
    api.failNext(
      "POST",
      "/workflows",
      new ApiError(
        422,
        "VALIDATION_FAILED",
        "Some values are not valid.",
        [{ field: "definition/nodes/check/then", issue: "no_such_node" }],
        "req_9",
      ),
    );
    await user.type(await input(/^Name/), "x");
    await user.click(await button("Save"));
    expect((await canvas()).getAllByText("Needs attention")).toHaveLength(1);
    await user.click(await button("Add notify"));
    expect((await canvas()).queryByText("Needs attention")).toBeNull();
  });

  test("moves between the tabs with the arrow keys, and only the open tab is in the tab order", async () => {
    const { user } = open(NEW);
    const designer = await screen.findByRole("tab", { name: "Designer" });
    const json = screen.getByRole("tab", { name: "JSON" });
    expect(json.getAttribute("tabindex")).toBe("-1");
    designer.focus();
    await user.keyboard("{ArrowRight}");
    expect(json.getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(json);
    await user.keyboard("{ArrowLeft}");
    expect(designer.getAttribute("aria-selected")).toBe("true");
  });

  test("draws what it can of JSON typed by hand instead of failing", async () => {
    const { user } = open(NEW);
    await user.click(await screen.findByRole("tab", { name: "JSON" }));
    fireEvent.change(await input(/^Definition/), {
      target: {
        value: JSON.stringify({
          start: "constructor",
          nodes: { ok: { type: "teleport" }, bad: null },
        }),
      },
    });
    await user.click(screen.getByRole("tab", { name: "Designer" }));
    await user.click((await canvas()).getByRole("button", { name: /^Step ok,/ }));
    expect(await screen.findByText(/not one the designer knows/)).toBeTruthy();
  });

  test("keeps JSON that is typed only while it is valid", async () => {
    const { user, writes } = open(NEW);
    await user.type(await input(/^Name/), "x");
    await user.click(await button("Add shape"));
    const panel = within(await screen.findByRole("complementary", { name: "Node shape" }));
    const output = panel.getByLabelText("Output (JSON)");
    fireEvent.change(output, { target: { value: '{ "ok": ' } });
    expect(panel.getByText(/not valid JSON, so the last valid version is kept/)).toBeTruthy();
    fireEvent.change(output, { target: { value: '{ "ok": true }' } });
    expect(panel.queryByText(/not valid JSON/)).toBeNull();
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    expect(saved(writes).nodes.shape).toEqual({ type: "map", output: { ok: true } });
  });

  test("the JSON tab and the designer show the same workflow", async () => {
    const { user } = open(NEW);
    await user.click(await button("Add notify"));
    await user.click(screen.getByRole("tab", { name: "JSON" }));
    expect(((await input(/^Definition/)) as HTMLTextAreaElement).value).toContain('"notify"');

    fireEvent.change(await input(/^Definition/), {
      target: {
        value: JSON.stringify({ start: "only", nodes: { only: { type: "map", output: {} } } }),
      },
    });
    await user.click(screen.getByRole("tab", { name: "Designer" }));
    expect((await canvas()).getByRole("button", node("only"))).toBeTruthy();

    await user.click(screen.getByRole("tab", { name: "JSON" }));
    fireEvent.change(await input(/^Definition/), { target: { value: "{ nope" } });
    await user.click(screen.getByRole("tab", { name: "Designer" }));
    expect(screen.getByText(/cannot be drawn/)).toBeTruthy();
  });

  test("edits a saved workflow and sends the change to that workflow", async () => {
    const stored = {
      id: "wfl_1",
      project_id: "prj_1",
      project: "prj_1",
      name: "Too hot",
      description: "",
      definition: {
        start: "only",
        nodes: { only: { type: "notify", channel: "Ops", text: "hot" } },
      },
    } satisfies FakeData["workflows"][number];
    const { user, writes } = open("/o/org_1/p/prj_1/e/env_1/workflows/wfl_1", {
      ...seeded(),
      workflows: [stored],
    });
    await user.click((await canvas()).getByRole("button", node("only")));
    const panel = within(await screen.findByRole("complementary", { name: "Node only" }));
    await user.clear(panel.getByLabelText("Channel"));
    await user.type(panel.getByLabelText("Channel"), "Night shift");
    await user.click(await button("Save"));

    await waitFor(() => expect(writes()).toHaveLength(1));
    expect(writes()[0]).toMatchObject({ method: "PATCH", path: `${PROJECT}/workflows/wfl_1` });
    expect(saved(writes).nodes.only).toMatchObject({ channel: "Night shift" });
  });
});

describe("runtimes", () => {
  const STAGING = "/o/org_1/p/prj_1/e/env_1/runtimes";
  const API = "/organizations/org_1/projects/prj_1/environments/env_1/runtimes";
  const runtime = (
    id: string,
    change: Partial<FakeData["runtimes"][number]> = {},
  ): FakeData["runtimes"][number] => ({
    id,
    environment_id: "env_1",
    name: `Runtime ${id}`,
    poll_seconds: 30,
    status: "active",
    enrolled_at: "2026-01-01T00:00:00Z",
    last_seen_at: new Date().toISOString(),
    bundle_sequence: 1766000000000000,
    buffered: 0,
    dropped: 0,
    created_at: "2026-01-01T00:00:00Z",
    ...change,
  });
  const data = (...runtimes: FakeData["runtimes"]): Partial<FakeData> => ({
    ...seeded(),
    runtimes,
  });
  const card = async (name: string) => within(await screen.findByRole("listitem", { name }));

  test("leads from the sidebar and starts empty", async () => {
    const { user } = open(BASE);
    await user.click(await screen.findByRole("link", { name: "Runtimes" }));
    await screen.findByText("No runtimes in Staging yet");
    expect(path()).toBe(STAGING);
    expect(await button("Add the first runtime")).toBeTruthy();
  });

  test("adds a runtime and shows the enrolment command once", async () => {
    const { user, writes } = open(STAGING);
    await user.click(await button("Add the first runtime"));
    await user.type(await input("Name"), "  Boiler room ");
    await user.click(await button("Add the runtime"));

    const enrol = within(await screen.findByRole("region", { name: "Enrol Boiler room" }));
    expect(writes()).toEqual([
      { method: "POST", path: API, body: { name: "Boiler room", poll_seconds: 30 } },
    ]);
    const command = enrol.getByLabelText("Enrolment command").textContent ?? "";
    expect(command).toContain("axtrelia-edge enrol --control ");
    expect(command).toContain(window.location.origin);
    expect(command).toContain("--token axe1.org_1.rtm_1.secret-rtm_1");
    expect(enrol.getByText(/works once and for 24 hours/)).toBeTruthy();

    // The runtime is in the list, waiting for the device.
    const listed = await card("Boiler room");
    expect(listed.getByText("Waiting for enrolment")).toBeTruthy();

    await user.click(enrol.getByRole("button", { name: "Copy the command" }));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeTruthy();
    expect(await navigator.clipboard.readText()).toBe(command);

    // Done: the token is gone from the screen, and nothing keeps it.
    await user.click(enrol.getByRole("button", { name: "I have enrolled it" }));
    expect(screen.queryByText(/secret-rtm_1/)).toBeNull();
    expect(screen.queryByRole("region", { name: "Enrol Boiler room" })).toBeNull();
  });

  test("will not add a runtime with no name or a silly interval", async () => {
    const { user, writes } = open(STAGING);
    await user.click(await button("Add the first runtime"));
    const add = (await button("Add the runtime")) as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    await user.type(await input("Name"), "Gate");
    expect(add.disabled).toBe(false);
    const seconds = await input("Read every (seconds)");
    for (const bad of ["4", "3601", "abc", "1.5", ""]) {
      await user.clear(seconds);
      if (bad) await user.type(seconds, bad);
      expect(add.disabled, bad).toBe(true);
    }
    await user.clear(seconds);
    await user.type(seconds, "5");
    expect(add.disabled).toBe(false);
    await user.click(add);
    await screen.findByRole("region", { name: "Enrol Gate" });
    expect(writes()[0]?.body).toEqual({ name: "Gate", poll_seconds: 5 });
  });

  test("says when the name is taken and keeps the form", async () => {
    const { user } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    await user.click(await button("Add a runtime"));
    await user.type(await input("Name"), "Gate");
    await user.click(await button("Add the runtime"));
    expect(await screen.findByText(/already used/)).toBeTruthy();
    expect(((await input("Name")) as HTMLInputElement).value).toBe("Gate");
    expect(screen.queryByRole("region", { name: /Enrol/ })).toBeNull();
  });

  test("the form can be cancelled", async () => {
    const { user, writes } = open(STAGING, data(runtime("rtm_1")));
    await user.click(await button("Add a runtime"));
    await user.click(await button("Cancel"));
    expect(screen.queryByLabelText("Name")).toBeNull();
    expect(await button("Add a runtime")).toBeTruthy();
    expect(writes()).toEqual([]);
  });

  test("tells online, offline, waiting and revoked apart", async () => {
    open(
      STAGING,
      data(
        runtime("rtm_1", { name: "Fresh" }),
        runtime("rtm_2", { name: "Silent", last_seen_at: "2026-01-01T00:00:00Z" }),
        runtime("rtm_3", {
          name: "New",
          status: "pending",
          last_seen_at: null,
          bundle_sequence: null,
        }),
        runtime("rtm_4", { name: "Gone", status: "revoked" }),
      ),
    );
    expect((await card("Fresh")).getByText("Online")).toBeTruthy();
    expect((await card("Silent")).getByText("Offline")).toBeTruthy();
    const waiting = await card("New");
    expect(waiting.getByText("Waiting for enrolment")).toBeTruthy();
    expect(waiting.getByText("none yet")).toBeTruthy();
    const gone = await card("Gone");
    expect(gone.getByText("Revoked")).toBeTruthy();
    expect(gone.queryByRole("button", { name: "Revoke" })).toBeNull();
  });

  test("shows what a runtime holds, and warns when it had to drop readings", async () => {
    open(
      STAGING,
      data(
        runtime("rtm_1", { name: "Calm", buffered: 4 }),
        runtime("rtm_2", { name: "Cut off", buffered: 10000, dropped: 250 }),
      ),
    );
    const calm = await card("Calm");
    expect(calm.getByText("Reads every 30 seconds")).toBeTruthy();
    expect(calm.getByText("4")).toBeTruthy();
    expect(calm.queryByRole("note")).toBeNull();
    const cut = await card("Cut off");
    expect(cut.getByText("250")).toBeTruthy();
    expect(cut.getByRole("note").textContent).toMatch(/oldest readings were let go/);
  });

  test("shows the recent readings of a runtime", async () => {
    const { user, api } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    api.data.runtimeReadings.push(
      {
        runtime_id: "rtm_1",
        key: "a",
        data_point: "Supply temperature",
        value: 24.5,
        occurred_at: "2026-01-01T10:00:02Z",
        received_at: "2026-01-01T10:00:03Z",
      },
      {
        runtime_id: "rtm_1",
        key: "b",
        data_point: "Starts",
        value: 77,
        occurred_at: "2026-01-01T10:00:01Z",
        received_at: "2026-01-01T10:00:03Z",
      },
      {
        runtime_id: "rtm_other",
        key: "c",
        data_point: "Not mine",
        value: 1,
        occurred_at: "2026-01-01T10:00:00Z",
        received_at: "2026-01-01T10:00:03Z",
      },
    );
    const gate = await card("Gate");
    await user.click(gate.getByRole("button", { name: "Recent readings" }));
    const table = await gate.findByRole("table", { name: "Recent readings from Gate" });
    expect(within(table).getByRole("row", { name: /Supply temperature 24.5/ })).toBeTruthy();
    expect(within(table).getByRole("row", { name: /Starts 77/ })).toBeTruthy();
    expect(within(table).queryByText("Not mine")).toBeNull();
    expect(gate.getByRole("button", { name: "Refresh readings" })).toBeTruthy();
  });

  test("says so when a runtime has sent nothing", async () => {
    const { user } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    const gate = await card("Gate");
    await user.click(gate.getByRole("button", { name: "Recent readings" }));
    expect(await gate.findByText("Gate has not sent any readings yet.")).toBeTruthy();
  });

  test("revoking asks twice and can be dropped", async () => {
    const { user, writes } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    const gate = await card("Gate");
    await user.click(gate.getByRole("button", { name: "Revoke" }));
    expect(gate.getByText(/Revoke Gate\?/)).toBeTruthy();
    await user.click(gate.getByRole("button", { name: "Keep it" }));
    expect(writes()).toEqual([]);

    await user.click(gate.getByRole("button", { name: "Revoke" }));
    await user.click(gate.getByRole("button", { name: "Revoke it" }));
    await waitFor(() => expect(gate.getByText("Revoked")).toBeTruthy());
    expect(writes()).toEqual([{ method: "POST", path: `${API}/rtm_1/revoke`, body: {} }]);
    expect(gate.queryByRole("button", { name: "Revoke" })).toBeNull();
  });

  test("shows a refused revoke instead of pretending", async () => {
    const { user, api } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    api.failNext(
      "POST",
      "/revoke",
      new ApiError(403, "PERMISSION_DENIED", "You may not do that.", [], "req_test"),
    );
    const gate = await card("Gate");
    await user.click(gate.getByRole("button", { name: "Revoke" }));
    await user.click(gate.getByRole("button", { name: "Revoke it" }));
    expect(await gate.findByText(/may not do that/i)).toBeTruthy();
    expect(gate.getByText("Online")).toBeTruthy();
  });

  test("refreshes on request and keeps the list while it does", async () => {
    const { user, api } = open(STAGING, data(runtime("rtm_1", { name: "Gate" })));
    await card("Gate");
    const reads = () => api.calls.filter((c) => c.method === "GET" && c.path === API).length;
    const before = reads();
    api.hear("rtm_1", { buffered: 12 });
    await user.click(await button("Refresh"));
    await waitFor(() => expect(reads()).toBe(before + 1));
    expect((await card("Gate")).getByText("12")).toBeTruthy();
  });

  test("keeps the section when the environment changes", async () => {
    const { user } = open(STAGING, data());
    await screen.findByText("No runtimes in Staging yet");
    await user.selectOptions(await screen.findByLabelText("Environment"), "Production");
    await screen.findByText("No runtimes in Production yet");
    expect(path()).toBe("/o/org_1/p/prj_1/e/env_2/runtimes");
  });
});
