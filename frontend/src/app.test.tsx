/** The screens together, against a stand-in API. */
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router";
import { afterEach, describe, expect, test, vi } from "vitest";

import { App } from "./App.tsx";
import { ApiError } from "./lib/api.ts";
import type { Auth } from "./lib/auth.ts";
import { ServicesContext } from "./services.ts";
import { type FakeData, fakeApi, modbus, rest, seeded } from "./testing.ts";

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
