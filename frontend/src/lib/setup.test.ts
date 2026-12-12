import { expect, test } from "vitest";

import { fakeApi } from "../testing.ts";
import { setUp } from "./setup.ts";

const input = { organization: " Demo ", workspace: "Plant North", project: "Cooling loop" };

test("creates the organization, workspace, project and two environments", async () => {
  const api = fakeApi();
  const created: string[] = [];
  const result = await setUp(api, input, (id) => created.push(id));

  expect(api.data.organizations).toEqual([{ id: "org_1", name: "Demo" }]);
  expect(api.data.environments.map((e) => e.kind)).toEqual(["staging", "production"]);
  expect(created).toEqual(["org_1"]);
  expect(result).toEqual({ organization: "org_1", project: "prj_1", environment: "env_1" });
});

test("can be run again after a step failed, without making anything twice", async () => {
  const api = fakeApi();
  api.failNext("POST", "/environments");
  let organizationId: string | undefined;
  await expect(setUp(api, input, (id) => (organizationId = id))).rejects.toThrow();

  await setUp(api, { ...input, organizationId });

  expect(api.data.organizations).toHaveLength(1);
  expect(api.data.workspaces).toHaveLength(1);
  expect(api.data.projects).toHaveLength(1);
  expect(api.data.environments).toHaveLength(2);
});
