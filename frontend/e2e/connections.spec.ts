/**
 * From signing in to a tested, stored connection, in a real browser against the real service,
 * database and identity provider. Only the target system is a stand-in.
 */
import { createServer as createSocketServer, type Server as SocketServer } from "node:net";
import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { createServer, type Server } from "node:http";
import { mkdtempSync } from "node:fs";
import { networkInterfaces, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import AxeBuilder from "@axe-core/playwright";
import { type Page, expect, test } from "@playwright/test";

const TOKEN = "e2e-target-token";
const stamp = Date.now().toString(36);
const organization = `E2E ${stamp}`;

let target: Server;
let targetUrl: string;
/** What the target system was asked to do, to check what a run did. */
const asked: { method?: string; url?: string; key?: string; body: string }[] = [];
let device: SocketServer;
/** What the Telegram stand-in was asked to send. */
const chat: string[] = [];
let telegram: Server;
let deviceAddress: { host: string; port: number };

/** A private address of this machine: the service refuses loopback targets. */
function privateAddress() {
  const found = Object.values(networkInterfaces())
    .flat()
    .find(
      (i) =>
        i?.family === "IPv4" &&
        !i.internal &&
        /^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)/.test(i.address),
    );
  if (!found) throw new Error("this machine has no private IPv4 address for the target stub");
  return found.address;
}

test.beforeAll(async () => {
  const host = privateAddress();
  target = createServer((request, response) => {
    const ok = request.headers.authorization === `Bearer ${TOKEN}`;
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      if (request.method === "POST") {
        asked.push({
          method: request.method,
          url: request.url,
          key: request.headers["idempotency-key"] as string | undefined,
          body,
        });
      }
      response.writeHead(ok ? 200 : 401, { "content-type": "application/json" }).end("{}");
    });
  });
  await new Promise<void>((resolve) => target.listen(0, host, resolve));
  const address = target.address();
  if (!address || typeof address === "string") throw new Error("the stub has no port");
  targetUrl = `http://${host}:${address.port}`;

  // Telegram, where the service was told to look for it: TELEGRAM_API_ADDR in api.mjs.
  telegram = createServer((request, response) => {
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      const answer = request.url?.endsWith("/sendMessage")
        ? (chat.push((JSON.parse(body) as { text: string }).text), { message_id: 77 })
        : {};
      response
        .writeHead(200, { "content-type": "application/json" })
        .end(JSON.stringify({ ok: true, result: answer }));
    });
  });
  await new Promise<void>((resolve) => telegram.listen(20090, "127.0.0.1", resolve));

  // A Modbus device that holds the value 42 in every holding register, and refuses nothing
  // it does not understand: the service only reads, so only function 3 arrives.
  device = createSocketServer((socket) => {
    socket.on("data", (request) => {
      if (request.length < 12 || request.readUInt8(7) !== 3) return void socket.destroy();
      const count = request.readUInt16BE(10);
      const body = Buffer.alloc(2 * count);
      for (let i = 0; i < count; i += 1) body.writeUInt16BE(42, 2 * i);
      const head = Buffer.alloc(9);
      head.writeUInt16BE(request.readUInt16BE(0), 0);
      head.writeUInt16BE(3 + body.length, 4);
      head.writeUInt8(request.readUInt8(6), 6);
      head[7] = 3;
      head[8] = body.length;
      socket.write(Buffer.concat([head, body]));
    });
  });
  await new Promise<void>((resolve) => device.listen(0, host, resolve));
  const port = device.address();
  if (!port || typeof port === "string") throw new Error("the device has no port");
  deviceAddress = { host, port: port.port };
});

test.afterAll(async () => {
  await new Promise((resolve) => target.close(resolve));
  await new Promise((resolve) => device.close(resolve));
  await new Promise((resolve) => telegram.close(resolve));
});

let screens = 0;

const root = join(fileURLToPath(new URL(".", import.meta.url)), "..", "..");
/** The runtime program that runs next to a device, started from the command the screen shows. */
let edge: ChildProcess | undefined;

test.afterEach(() => {
  edge?.kill();
});

/**
 * WCAG 2.2 A and AA, in the light and in the dark theme. With `SCREENSHOTS=1` each screen is also
 * saved under `test-results/`, to look at.
 */
async function accessible(page: Page) {
  if (process.env.SCREENSHOTS) {
    screens += 1;
    await page.screenshot({ path: `test-results/screen-${screens}.png` });
  }
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const report = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze();
    const found = report.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target)}`);
    expect(found, `accessibility in ${colorScheme}`).toEqual([]);
  }
  await page.emulateMedia({ colorScheme: "light" });
}

test("sign in, set up a project, connect a system and test it", async ({ page }) => {
  const crashes: string[] = [];
  page.on("pageerror", (error) => crashes.push(error.message));

  await test.step("sign in at the identity provider", async () => {
    await page.goto("/welcome");
    await expect(page.getByRole("button", { name: "Continue to sign in" })).toBeVisible();
    await accessible(page);
    await page.getByRole("button", { name: "Continue to sign in" }).click();
    await page.getByLabel("Username or email").fill("ada");
    await page.getByRole("textbox", { name: "Password" }).fill("ada-dev-only");
    await page.getByRole("button", { name: "Sign In" }).click();
    await expect(page).toHaveURL(/\/welcome$/);
  });

  await test.step("create an organization with a project", async () => {
    await page.getByLabel("Organization name").fill(organization);
    await page.getByLabel("First workspace").fill("Plant North");
    await page.getByLabel("First project").fill("Cooling loop");
    await accessible(page);
    await page.getByRole("button", { name: "Create" }).click();
    await expect(page.getByText("No connections in Staging yet")).toBeVisible();
    await accessible(page);
  });

  await test.step("a wrong token fails the test and says why", async () => {
    await page.getByRole("link", { name: "New connection" }).click();
    await page.getByRole("radio", { name: /REST API/ }).check();
    await page.getByLabel("Name (required)").fill("Ticketing");
    await page.getByLabel("Base URL").fill(targetUrl);
    await page.getByLabel("Authentication").selectOption("bearer");
    await page.getByLabel("Token").fill("wrong-token");
    await page.getByRole("button", { name: "Test connection" }).click();
    await expect(page.getByText(/\(authentication, status 401\)/)).toBeVisible();
    await accessible(page);
  });

  await test.step("the right token works, and saving keeps it out of the page", async () => {
    await page.getByLabel("Token").fill(TOKEN);
    await page.getByRole("button", { name: "Test connection" }).click();
    await expect(page.getByText(/The target answered in \d+ ms/)).toBeVisible();
    await page.getByRole("button", { name: "Save" }).click();

    const card = page.getByRole("listitem", { name: "Ticketing" });
    await card.getByRole("button", { name: "Test" }).click();
    await expect(card.getByText("It works")).toBeVisible();
    await accessible(page);
    expect(await page.content()).not.toContain(TOKEN);
  });

  await test.step("the stored credential survives a rename and a reload", async () => {
    await page.getByRole("link", { name: "Edit" }).click();
    await expect(page.getByText("Stored. Enter a new value to replace it.")).toBeVisible();
    await expect(page.getByLabel("Token")).toHaveValue("");
    await page.getByLabel("Name (required)").fill("Service desk");
    await page.getByRole("button", { name: "Save" }).click();
    const card = page.getByRole("listitem", { name: "Service desk" });
    await expect(card).toBeVisible();

    await page.reload();
    await card.getByRole("button", { name: "Test" }).click();
    await expect(card.getByText("It works")).toBeVisible();
  });

  await test.step("production is separate and empty", async () => {
    await page.getByLabel("Environment").selectOption({ label: "Production" });
    await expect(page.getByText("No connections in Production yet")).toBeVisible();
    await page.getByLabel("Environment").selectOption({ label: "Staging" });
  });

  await test.step("a Modbus device has a form of its own, with no credentials", async () => {
    await page.getByRole("link", { name: "New connection" }).click();
    await page.getByRole("radio", { name: /Modbus TCP/ }).check();
    await page.getByLabel("Name (required)").fill("Chiller");
    await page.getByLabel("Host (required)").fill(deviceAddress.host);
    await page.getByLabel("Port").fill(String(deviceAddress.port));
    await expect(page.getByLabel("Token")).toHaveCount(0);
    await expect(page.getByLabel("Allow writes")).toHaveCount(0);
    await accessible(page);
    await page.getByRole("button", { name: "Test connection" }).click();
    await expect(page.getByText(/The target answered in \d+ ms/)).toBeVisible();
    await page.getByRole("button", { name: "Save" }).click();
    const card = page.getByRole("listitem", { name: "Chiller" });
    await card.getByRole("button", { name: "Test" }).click();
    await expect(card.getByText("It works")).toBeVisible();
  });

  await test.step("an asset gets a data point, and reading it shows the device's value", async () => {
    await page.getByRole("link", { name: "Devices" }).click();
    await expect(page.getByText("No assets in Staging yet")).toBeVisible();
    await accessible(page);
    await page.getByRole("link", { name: "Add the first asset" }).click();
    await page.getByLabel("Name (required)").fill("Chiller 1");
    await page.getByLabel("Description").fill("North hall");
    await accessible(page);
    await page.getByRole("button", { name: "Save" }).click();

    const asset = page.getByRole("listitem", { name: "Chiller 1" });
    await expect(asset.getByText("No data points yet.")).toBeVisible();
    await asset.getByRole("link", { name: "Add data point" }).click();
    await page.getByLabel("Name (required)").fill("Outlet temperature");
    await page.getByLabel("Unit").fill("°C");
    await page.getByLabel("Connection (required)").selectOption({ label: "Chiller" });
    await page.getByLabel("Table (required)").selectOption("holding");
    await page.getByLabel("Address (required)").fill("100");
    await page.getByLabel("Count (required)").fill("1");
    await page.getByLabel("Data type").selectOption("u16");
    await expect(page.getByLabel("Value in the reading")).toHaveValue("/values/0");
    await accessible(page);
    await page.getByRole("button", { name: "Save" }).click();

    await expect(asset.getByText("Not read yet")).toBeVisible();
    await asset.getByRole("button", { name: "Read Outlet temperature" }).click();
    await expect(asset.getByText("42", { exact: true })).toBeVisible();
    await expect(asset.getByText("°C", { exact: true })).toBeVisible();
    await accessible(page);
  });

  await test.step("a channel is added, kept apart from the connections, and never shows its secret", async () => {
    // Discord has no stand-in here (its address is fixed), so nothing is sent through it from a
    // browser test; Telegram is tried below against a stand-in.
    const webhook = `https://discord.com/api/webhooks/123456789012345678/${"x".repeat(40)}`;
    await page.getByRole("link", { name: "Notifications" }).click();
    await expect(page.getByText("No channels in Staging yet")).toBeVisible();
    await expect(page.getByText("Nothing has been sent in Staging yet.")).toBeVisible();
    await accessible(page);

    await page.getByRole("link", { name: "Add a channel" }).click();
    await expect(page.getByRole("radio", { name: /Telegram/ })).toBeVisible();
    await expect(page.getByRole("radio", { name: /REST API/ })).toHaveCount(0);
    await expect(page.getByLabel("Allow writes")).toHaveCount(0);
    await page.getByRole("radio", { name: /Discord/ }).check();
    await page.getByLabel("Name (required)").fill("Alerts");
    await page.getByLabel("Channel webhook URL").fill("https://example.com/nope");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.getByText("Not in the expected form.")).toBeVisible();
    await accessible(page);
    await page.getByLabel("Channel webhook URL").fill(webhook);
    await page.getByRole("button", { name: "Save" }).click();

    const card = page.getByRole("listitem", { name: "Alerts" });
    await expect(card).toBeVisible();
    await expect(page.locator("body")).not.toContainText("x".repeat(40));
    await accessible(page);

    // It is a channel, so the list of connections does not show it.
    await page.getByRole("link", { name: "Connections" }).click();
    await expect(page.getByRole("listitem", { name: "Alerts" })).toHaveCount(0);

    // The stored webhook is kept when only the name changes.
    await page.getByRole("link", { name: "Notifications" }).click();
    await card.getByRole("link", { name: "Edit" }).click();
    await page.getByLabel("Name (required)").fill("On call");
    await page.getByRole("button", { name: "Save" }).click();
    const renamed = page.getByRole("listitem", { name: "On call" });
    await expect(renamed).toBeVisible();
    await renamed.getByRole("button", { name: "Delete" }).click();
    await renamed.getByRole("button", { name: "Delete it" }).click();
    await expect(page.getByText("No channels in Staging yet")).toBeVisible();

    // Telegram is another form, and a test message reaches its stand-in.
    await page.getByRole("link", { name: "Add a channel" }).click();
    await page.getByRole("radio", { name: /Telegram/ }).check();
    await page.getByLabel("Name (required)").fill("Ops chat");
    await page.getByLabel(/^Chat/).fill("-100");
    await page.getByLabel(/^Bot token/).fill("123456789:AAH-test_token_value_0123456789abcdef");
    await page.getByRole("button", { name: "Save" }).click();
    const ops = page.getByRole("listitem", { name: "Ops chat" });
    await ops.getByRole("button", { name: "Send a test message" }).click();
    await expect(ops.getByText("The provider took the message.")).toBeVisible();
    expect(chat).toHaveLength(1);
    expect(chat[0]).toMatch(/^Test message from AXTRELIA/);
    await expect(page.getByRole("table", { name: /Messages sent in Staging/ })).toBeVisible();
    await expect(page.locator("body")).not.toContainText("AAH-test_token");
    await accessible(page);
    await page.getByRole("link", { name: "Connections" }).click();
  });

  await test.step("a workflow reads the device and tells the system, and the run shows every step", async () => {
    // Writes are off until someone turns them on for the connection.
    await page.getByRole("link", { name: "Connections" }).click();
    await page
      .getByRole("listitem", { name: "Service desk" })
      .getByRole("link", { name: "Edit" })
      .click();
    await page.getByLabel("Allow writes").check();
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.getByRole("listitem", { name: "Service desk" })).toBeVisible();

    await page.getByRole("link", { name: "Workflows", exact: true }).click();
    await expect(page.getByText("No workflows yet")).toBeVisible();
    await accessible(page);
    await page.getByRole("link", { name: "Create the first workflow" }).click();
    await page.getByLabel(/^Name/).fill("Too hot");
    const definition = {
      start: "read",
      nodes: {
        read: {
          type: "read_point",
          asset: "Chiller 1",
          data_point: "Outlet temperature",
          next: "check",
        },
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
          input: {
            method: "POST",
            path: "/tickets",
            body: { temperature: { $ref: "/read/value" } },
          },
          next: "notify",
        },
        notify: {
          type: "notify",
          channel: "Ops chat",
          text: "Outlet is at {{/read/value}} {{/read/unit}}, above {{/input/limit}}.",
        },
      },
    };
    const broken = structuredClone(definition);
    broken.nodes.check.then = "nowhere";
    await page.getByRole("tab", { name: "JSON" }).click();
    await page.getByLabel(/^Definition/).fill(JSON.stringify(broken, null, 2));
    await page.getByRole("button", { name: "Save" }).click();
    await expect(
      page.getByText("check \u203A then: Goes to a node that is not defined."),
    ).toBeVisible();
    await accessible(page);

    await page.getByLabel(/^Definition/).fill(JSON.stringify(definition, null, 2));
    await expect(page.getByRole("list", { name: "Flow of this definition" })).toBeVisible();

    // The same workflow is drawn in the designer, where a node is picked and changed.
    await page.getByRole("tab", { name: "Designer" }).click();
    const canvas = page.getByRole("group", { name: "Workflow canvas" });
    await expect(canvas.getByRole("button", { name: /^Read read, start/ })).toBeVisible();
    await canvas.getByRole("button", { name: /^Notify notify/ }).click();
    const panel = page.getByRole("complementary", { name: "Node notify" });
    await expect(panel.getByLabel("Channel")).toHaveValue("Ops chat");
    await accessible(page);
    await panel
      .getByLabel("Message")
      .fill("Outlet is at {{/read/value}} {{/read/unit}}, above {{/input/limit}}.");
    await page.getByRole("button", { name: "Save" }).click();

    const card = page.getByRole("listitem", { name: "Too hot" });
    await expect(card.getByRole("list", { name: "Steps of Too hot" })).toBeVisible();
    await accessible(page);

    await card.getByRole("button", { name: "Run in Staging" }).click();
    await card.getByLabel(/Input for this run/).fill('{"limit": 20}');
    await card.getByRole("button", { name: "Start run" }).click();

    const steps = page.getByRole("region", { name: "Steps" });
    await expect(steps.getByText("Succeeded")).toHaveCount(4);
    await steps.getByText("Output of read").click();
    await expect(steps.getByText('"value": 42')).toBeVisible();
    await accessible(page);

    // The system was told once, with the key that makes a repeat harmless.
    expect(asked).toHaveLength(1);
    expect(asked[0]?.url).toBe("/tickets");
    expect(JSON.parse(asked[0]?.body ?? "{}")).toEqual({ temperature: 42 });
    expect(asked[0]?.key).toMatch(/^exe_[0-9a-z]+:tell$/);
    // And the chat was told, with the values of the run filled in.
    expect(chat).toHaveLength(2);
    expect(chat[1]).toBe("Outlet is at 42.0 \u00b0C, above 20.");

    // The record of messages names the run that sent it.
    await page.getByRole("link", { name: "Notifications" }).click();
    const sentRow = page.getByRole("row", { name: /Outlet is at 42\.0/ });
    await expect(sentRow.getByText("Sent")).toBeVisible();
    await sentRow.getByRole("link", { name: "A run, step notify" }).click();
    await expect(page.getByRole("region", { name: "Steps" }).getByText("Succeeded")).toHaveCount(4);

    await page.getByRole("link", { name: "Runs", exact: true }).click();
    const row = page.getByRole("row", { name: /Too hot/ });
    await expect(row.getByText("Succeeded")).toBeVisible();
    await accessible(page);

    // Production has none of this, and the section stays when the environment changes.
    await page.getByLabel("Environment").selectOption({ label: "Production" });
    await expect(page.getByText("No runs in Production yet")).toBeVisible();
    await page.getByLabel("Environment").selectOption({ label: "Staging" });
  });

  await test.step("a version is kept and deployed, and production waits for someone else", async () => {
    await page.getByRole("link", { name: "Deployments" }).click();
    const card = page.getByRole("listitem", { name: "Too hot" });
    await expect(
      card.getByText("No version is deployed, so Staging runs the draft."),
    ).toBeVisible();

    await card.getByRole("button", { name: "Keep the draft as a version" }).click();
    await card.getByLabel("What changed (optional)").fill("first alarm");
    await card.getByRole("button", { name: "Keep this version" }).click();
    await expect(card.getByRole("row", { name: /1 first alarm/ })).toBeVisible();

    // Outside production it takes effect at once.
    await card.getByRole("button", { name: "Deploy version 1 to Staging" }).click();
    await expect(card.getByText("Live: version 1")).toBeVisible();
    await accessible(page);

    // In production it waits, and the person who asked is not the one who may approve.
    await page.getByLabel("Environment").selectOption({ label: "Production" });
    const live = page.getByRole("listitem", { name: "Too hot" });
    await expect(
      live.getByText("Nothing runs in Production until a version is approved."),
    ).toBeVisible();
    await live.getByRole("button", { name: "Ask to deploy version 1 to Production" }).click();
    await expect(live.getByText("Version 1 waits for approval.")).toBeVisible();
    await live.getByRole("button", { name: "Approve version 1" }).click();
    await expect(live.getByText("Someone else has to approve this.")).toBeVisible();
    await expect(live.getByText("Not deployed")).toBeVisible();
    await accessible(page);

    // Until then nothing runs there.
    await page.getByRole("link", { name: "Workflows" }).click();
    await page.getByRole("button", { name: "Run in Production" }).click();
    await page.getByRole("button", { name: "Start run" }).click();
    await expect(
      page.getByText("This workflow is not deployed to this environment."),
    ).toBeVisible();
    await page.getByLabel("Environment").selectOption({ label: "Staging" });
  });

  await test.step("a runtime is enrolled with the command the screen shows, and its readings appear", async () => {
    // The real program, built here, run the way the screen says to run it.
    execFileSync("cargo", ["build", "--quiet", "-p", "edge-runtime"], { cwd: root });
    const program = join(
      root,
      "target",
      "debug",
      `axtrelia-edge${process.platform === "win32" ? ".exe" : ""}`,
    );
    const home = mkdtempSync(join(tmpdir(), "axtrelia-edge-"));

    await page.getByRole("link", { name: "Runtimes" }).click();
    await expect(page.getByText("No runtimes in Staging yet")).toBeVisible();
    await accessible(page);
    await page.getByRole("button", { name: "Add the first runtime" }).click();
    await page.getByLabel("Name").fill("Boiler room");
    await page.getByLabel("Read every (seconds)").fill("5");
    await accessible(page);
    await page.getByRole("button", { name: "Add the runtime" }).click();

    const command = (await page.getByLabel("Enrolment command").textContent()) ?? "";
    const [, control, token] = /--control (\S+) --token (\S+)/.exec(command) ?? [];
    expect(control, command).toBeTruthy();
    expect(token).toMatch(/^axe1\./);
    await accessible(page);
    const card = page.getByRole("listitem", { name: "Boiler room" });
    await expect(card.getByText("Waiting for enrolment")).toBeVisible();

    // On the device. Only the device calls out; nothing here listens.
    const env = { ...process.env, AXTRELIA_EDGE_DIR: home };
    execFileSync(program, ["enrol", "--control", control!, "--token", token!], { env });
    // The token is good once.
    expect(() =>
      execFileSync(program, ["enrol", "--control", control!, "--token", token!], {
        env: { ...process.env, AXTRELIA_EDGE_DIR: mkdtempSync(join(tmpdir(), "axtrelia-edge-")) },
        stdio: "pipe",
      }),
    ).toThrow();
    edge = spawn(program, ["run"], { env, stdio: "ignore" });

    await page.getByRole("button", { name: "I have enrolled it" }).click();
    await expect(page.getByText(token!)).toHaveCount(0);
    await expect(async () => {
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await expect(card.getByText("Online")).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 60_000 });

    await card.getByRole("button", { name: "Recent readings" }).click();
    const readings = card.getByRole("table", { name: "Recent readings from Boiler room" });
    await expect(readings.getByRole("row", { name: /Outlet temperature 42/ })).toBeVisible();
    await expect(card.getByText("Waiting to be sent")).toBeVisible();
    await accessible(page);

    // Revoked, it is not heard again.
    await card.getByRole("button", { name: "Revoke", exact: true }).click();
    await card.getByRole("button", { name: "Revoke it" }).click();
    await expect(card.getByText("Revoked")).toBeVisible();
    edge.kill();
    await page.getByRole("link", { name: "Devices" }).click();
  });

  await test.step("a refused input is shown, and nothing is stored", async () => {
    await page.getByRole("link", { name: "Devices" }).click();
    const asset = page.getByRole("listitem", { name: "Chiller 1" });
    await asset.getByRole("link", { name: "Edit Outlet temperature" }).click();
    await page.getByLabel("Count (required)").fill("999");
    await page.getByRole("button", { name: "Save" }).click();
    await expect(
      page.getByText("These values do not fit the operation. Check the ranges."),
    ).toBeVisible();
    await expect(page).toHaveURL(/\/points\//);
    await page.getByRole("link", { name: "Back to devices" }).click();
  });

  await test.step("a connection that a data point reads through cannot be deleted", async () => {
    await page.getByRole("link", { name: "Connections" }).click();
    const card = page.getByRole("listitem", { name: "Chiller" });
    await card.getByRole("button", { name: "Delete" }).click();
    await card.getByRole("button", { name: "Delete it" }).click();
    await expect(card.getByText("data points still read through it")).toBeVisible();
    await expect(card).toBeVisible();
  });

  await test.step("removing the asset takes its data points and frees the connection", async () => {
    await page.getByRole("link", { name: "Devices" }).click();
    const asset = page.getByRole("listitem", { name: "Chiller 1" });
    await asset.getByRole("button", { name: "Delete Chiller 1" }).click();
    await expect(asset.getByText("Delete Chiller 1 and its 1 data points?")).toBeVisible();
    await asset.getByRole("button", { name: "Delete it" }).click();
    await expect(page.getByText("No assets in Staging yet")).toBeVisible();

    await page.getByRole("link", { name: "Connections" }).click();
    const card = page.getByRole("listitem", { name: "Chiller" });
    await card.getByRole("button", { name: "Delete" }).click();
    await card.getByRole("button", { name: "Delete it" }).click();
    await expect(card).toHaveCount(0);
  });

  await test.step("deleting a workflow takes its runs with it", async () => {
    await page.getByRole("link", { name: "Workflows", exact: true }).click();
    await page.getByRole("button", { name: "Delete Too hot" }).click();
    await page.getByRole("button", { name: "Delete it" }).click();
    await expect(page.getByText("No workflows yet")).toBeVisible();
    await page.getByRole("link", { name: "Runs", exact: true }).click();
    await expect(page.getByText("No runs in Staging yet")).toBeVisible();
    await page.getByRole("link", { name: "Connections" }).click();
  });

  await test.step("delete the channel", async () => {
    await page.getByRole("link", { name: "Notifications" }).click();
    const ops = page.getByRole("listitem", { name: "Ops chat" });
    await ops.getByRole("button", { name: "Delete" }).click();
    await ops.getByRole("button", { name: "Delete it" }).click();
    await expect(page.getByText("No channels in Staging yet")).toBeVisible();
    await page.getByRole("link", { name: "Connections" }).click();
  });

  await test.step("delete the connection", async () => {
    const card = page.getByRole("listitem", { name: "Service desk" });
    await card.getByRole("button", { name: "Delete" }).click();
    await card.getByRole("button", { name: "Delete it" }).click();
    await expect(page.getByText("No connections in Staging yet")).toBeVisible();
  });

  await test.step("the dashboard counts what there is and says what needs a person", async () => {
    await page.getByRole("link", { name: "Dashboard" }).click();
    await expect(page.getByRole("region", { name: "Needs attention" })).toBeVisible();
    const tiles = page.getByRole("list", { name: "Summary" });
    await expect(tiles.getByRole("link", { name: /^Connections: 0,/ })).toBeVisible();
    await expect(tiles.getByRole("link", { name: /^Runtimes online: 0 of 0/ })).toBeVisible();
    await expect(page.getByRole("region", { name: "Latest runs" })).toBeVisible();
    await accessible(page);
    await tiles.getByRole("link", { name: /^Connections/ }).click();
    await expect(page).toHaveURL(/\/connections$/);
  });

  await test.step("the audit log shows what was done, including what was refused", async () => {
    await page.getByRole("link", { name: "Audit log" }).click();
    const table = page.getByRole("table", { name: "Audit log, newest first" });
    await expect(table.getByRole("row", { name: /runtime\.create/ })).toBeVisible();
    await accessible(page);
    // The approval of one's own deployment was refused earlier, and the refusal is kept.
    await page.getByLabel("Outcome").selectOption("denied");
    await page.getByRole("button", { name: "Filter" }).click();
    await expect(table.getByRole("row", { name: /deployment\.approve.*Refused/ })).toBeVisible();
    await expect(table.getByRole("row", { name: /Allowed/ })).toHaveCount(0);
    await accessible(page);
    await page.getByLabel("Outcome").selectOption("allowed");
    await page.getByLabel("Action starts with").fill("runtime.");
    await page.getByRole("button", { name: "Filter" }).click();
    await expect(table.getByRole("row", { name: /runtime\.revoke/ })).toBeVisible();
    await expect(table.getByRole("row", { name: /workspace\.create/ })).toHaveCount(0);
  });

  await test.step("members show their roles, and nobody can widen their own access", async () => {
    await page.getByRole("link", { name: "Members" }).click();
    const me = page.getByRole("listitem").filter({ hasText: "Organization owner" });
    await expect(me.getByText(/Whole organization/)).toBeVisible();
    await accessible(page);
    await me.getByRole("button", { name: /^Give a role to/ }).click();
    await expect(me.getByRole("button", { name: "Give the role" })).toBeDisabled();
    await me.getByLabel("Role").selectOption({ label: "Organization owner" });
    await me.getByRole("button", { name: "Give the role" }).click();
    await expect(me.getByRole("alert")).toBeVisible();
    await accessible(page);
  });

  await test.step("settings lay out the organization, and an environment is added", async () => {
    await page.getByRole("link", { name: "Settings" }).click();
    await expect(
      page.getByRole("region", { name: "Your account" }).getByText(/^usr_/),
    ).toBeVisible();
    await accessible(page);
    await page.getByRole("button", { name: /^Add an environment to/ }).click();
    await page.getByLabel("Environment name").fill("Lab");
    await page.getByLabel("Kind").selectOption("development");
    await page.getByRole("button", { name: "Add", exact: true }).click();
    await expect(page.locator(".grant").getByText("Lab", { exact: true })).toBeVisible();
    await expect(
      page.getByRole("combobox", { name: "Environment" }).getByRole("option", { name: "Lab" }),
    ).toHaveCount(1);
    await accessible(page);
    await page.getByRole("link", { name: "Connections" }).click();
  });

  await test.step("sign out closes the screens", async () => {
    await page.getByRole("button", { name: "Sign out" }).click();
    await expect(page.getByRole("button", { name: "Continue to sign in" })).toBeVisible();
    await page.goto("/");
    await expect(page).toHaveURL(/\/sign-in/);
  });

  expect(crashes).toEqual([]);
});
