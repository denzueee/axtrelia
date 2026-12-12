import { describe, expect, test } from "vitest";

import { modbus, rest } from "../testing.ts";
import type { Manifest } from "./connections.ts";
import {
  build,
  buildInput,
  defaultValuePath,
  initialInput,
  initialValues,
  operationFields,
  placeIssues,
  visibleFields,
} from "./schema.ts";

const keys = (manifest: Manifest, values = initialValues(manifest)) =>
  visibleFields(manifest, values).map((field) => field.key);

const manifest: Manifest = {
  ...rest,
  config_schema: {
    type: "object",
    required: ["host", "unit"],
    properties: {
      host: { type: "string", title: "Host" },
      unit: { type: "integer" },
      scale: { type: "number" },
      swap: { type: "boolean" },
      points: { type: "array" },
      mode: { type: "integer", enum: [1, 2], default: 1 },
    },
  },
  auth_schema: { type: "object", properties: {} },
  ui_schema: null,
};

describe("a form from a manifest", () => {
  test("follows the order of the manifest and hides what the choice does not use", () => {
    expect(keys(rest)).toEqual([
      "config/base_url",
      "config/auth_type",
      "config/headers",
      "config/health_path",
    ]);
    const basic = { ...initialValues(rest), "config/auth_type": "basic" };
    expect(keys(rest, basic)).toContain("auth/username");
    expect(keys(rest, basic)).toContain("auth/password");
    expect(keys(rest, basic)).not.toContain("auth/token");
  });

  test("knows what kind of input each field needs", () => {
    const kinds = Object.fromEntries(
      visibleFields(rest, { ...initialValues(rest), "config/auth_type": "api_key" }).map((f) => [
        f.name,
        f.kind,
      ]),
    );
    expect(kinds).toEqual({
      base_url: "text",
      auth_type: "choice",
      api_key_header: "text",
      headers: "pairs",
      health_path: "text",
      api_key: "secret",
    });
  });

  test("sends neither hidden nor empty fields", () => {
    const values = {
      ...initialValues(rest),
      "config/base_url": "https://api.example.com",
      "config/auth_type": "bearer",
      "config/api_key_header": "left over",
      "auth/token": "t",
      "auth/password": "left over",
    };
    expect(build(rest, values)).toEqual({
      config: { base_url: "https://api.example.com", auth_type: "bearer", health_path: "/" },
      credentials: { token: "t" },
      problems: {},
    });
  });

  test("converts numbers, choices, switches and JSON", () => {
    const built = build(manifest, {
      "config/host": "10.0.0.5",
      "config/unit": "7",
      "config/scale": "0.1",
      "config/swap": true,
      "config/points": "[1]",
      "config/mode": "2",
    });
    expect(built.config).toEqual({
      host: "10.0.0.5",
      unit: 7,
      scale: 0.1,
      swap: true,
      points: [1],
      mode: 2,
    });
  });

  test("says what cannot be sent", () => {
    const built = build(manifest, {
      "config/host": "",
      "config/unit": "1.5",
      "config/scale": "x",
      "config/points": "[",
    });
    expect(built.problems).toEqual({
      "config/host": "Required.",
      "config/unit": "Enter a whole number.",
      "config/scale": "Enter a number.",
      "config/points": "Enter valid JSON.",
    });
  });

  test("refuses header lines without a name or listed twice", () => {
    const base = { ...initialValues(rest), "config/base_url": "https://api.example.com" };
    const problem = (pairs: [string, string][]) =>
      build(rest, { ...base, "config/headers": pairs }).problems["config/headers"];
    expect(problem([["", "x"]])).toBe("Give every line a name.");
    expect(
      problem([
        ["X-A", "1"],
        ["x-a", "2"],
      ]),
    ).toBe("A name is listed twice.");
    expect(problem([["", ""]])).toBeUndefined();
  });

  test("shows stored settings and leaves secrets empty", () => {
    const values = initialValues(rest, {
      base_url: "https://api.example.com",
      auth_type: "bearer",
      headers: { "X-Site": "north" },
    });
    expect(values["config/base_url"]).toBe("https://api.example.com");
    expect(values["config/headers"]).toEqual([["X-Site", "north"]]);
    expect(values["auth/token"]).toBe("");
  });

  test("puts a refusal on its field and keeps the rest", () => {
    const placed = placeIssues(
      ["config/base_url", "config/headers", "name"],
      [
        { field: "config/base_url", issue: "address_not_allowed" },
        { field: "config/headers/Cookie", issue: "not_allowed" },
        { field: "name", issue: "something_new" },
        { field: "credentials", issue: "required_when_settings_change" },
      ],
    );
    expect(placed.byField).toEqual({
      "config/base_url": "This address is not allowed.",
      "config/headers": "Cookie: Not allowed here.",
      name: "Refused (something_new).",
    });
    expect(placed.other).toEqual([
      "credentials: Enter the credentials again when settings change.",
    ]);
  });
});

describe("the Modbus TCP form", () => {
  test("has no credentials and sends numbers, with the defaults the device usually has", () => {
    expect(keys(modbus)).toEqual([
      "config/host",
      "config/port",
      "config/unit_id",
      "config/timeout_ms",
    ]);
    const values = { ...initialValues(modbus), "config/host": "10.0.0.5" };
    expect(build(modbus, values)).toEqual({
      config: { host: "10.0.0.5", port: 502, unit_id: 1, timeout_ms: 3000 },
      credentials: {},
      problems: {},
    });
  });

  test("asks for the host and whole numbers", () => {
    const values = { ...initialValues(modbus), "config/port": "50.2" };
    const { problems } = build(modbus, values);
    expect(problems["config/host"]).toBeDefined();
    expect(problems["config/port"]).toBe("Enter a whole number.");
  });
});

describe("the input of an operation", () => {
  const fields = operationFields(modbus, "read_registers");
  const typed = (values: Record<string, string>) => ({
    ...initialInput(fields),
    ...Object.fromEntries(Object.entries(values).map(([name, text]) => [`input/${name}`, text])),
  });

  test("lists the fields in the order the manifest gives", () => {
    expect(fields.map((f) => f.key)).toEqual(
      modbus.ui_schema!.order!.input!.read_registers!.map((name) => `input/${name}`),
    );
    expect(fields.filter((f) => f.required).map((f) => f.name)).toEqual([
      "table",
      "address",
      "count",
    ]);
    expect(fields.find((f) => f.name === "table")?.options).toEqual([
      "holding",
      "input",
      "coils",
      "discrete",
    ]);
  });

  test("has no fields for an operation the connector does not have", () => {
    expect(operationFields(modbus, "write_registers")).toEqual([]);
  });

  test("turns what was typed into an input and leaves empty fields out", () => {
    const built = buildInput(
      fields,
      typed({ table: "holding", address: "100", count: "2", data_type: "i16", scale: "0.1" }),
    );
    expect(built.problems).toEqual({});
    expect(built.input).toEqual({
      table: "holding",
      address: 100,
      count: 2,
      data_type: "i16",
      scale: 0.1,
    });
  });

  test("says what is missing or not a number", () => {
    const built = buildInput(fields, typed({ address: "10.5", count: "x" }));
    expect(built.problems).toEqual({
      "input/table": "Required.",
      "input/address": "Enter a whole number.",
      "input/count": "Enter a whole number.",
    });
  });

  test("shows a stored input as typed text", () => {
    const values = initialInput(fields, { table: "input", address: 7, count: 1, scale: 0.5 });
    expect(values["input/table"]).toBe("input");
    expect(values["input/address"]).toBe("7");
    expect(values["input/scale"]).toBe("0.5");
    expect(values["input/data_type"]).toBe("");
  });

  test("picks the first decoded value when the operation has decoded values", () => {
    expect(defaultValuePath(modbus, "read_registers")).toBe("/values/0");
    expect(defaultValuePath(rest, "get")).toBe("");
  });
});
