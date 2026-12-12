# 12 - Demonstration of the first slice

A simulated chiller reads 24.5 °C. A workflow reads it, finds it above a limit, opens a ticket in a business system and tells a chat. About ten minutes on a laptop.

The same path runs without anyone watching in two places, and a change that breaks it fails the build: `crates/control-api/tests/api_slice.rs` (through the API, with another organization that sees none of it) and `frontend/e2e/connections.spec.ts` (through the browser).

## Before you start

- The service and the web app run as in the [README](../README.md#development): `docker compose --profile idp up -d --wait`, the exports, `migrate`, `cargo run -p control-api`, then `pnpm dev` in `frontend/`. Sign in as `ada` / `ada-dev-only`.
- A chat to tell. Either:
  - **Telegram**: make a bot with @BotFather, send it any message, and read your chat id from `https://api.telegram.org/bot<token>/getUpdates`. You need the bot token and the chat id. Leave `TELEGRAM_API_ADDR` unset: it points Telegram at a local stand-in, and a message would never reach the real chat.
  - **Discord**: in a channel, Settings, Integrations, Webhooks, New Webhook, Copy Webhook URL.
- A business system. Anything that answers a `POST /tickets`: `npx http-echo-server`, a request bin of your own, or `python -m http.server` is not enough since it refuses POST. It must be on a private address (the service only dials private addresses for plain `http`, and only with `ALLOW_PRIVATE_EGRESS=true`).

## Steps

1. **The device.** In a terminal: `cargo run -p modbus-sim --example device`. It prints the port and holds 24.5 in holding registers 2 and 3. Pass another number to change it: `... --example device 31`.
2. **Organization.** Create one with a workspace and a project. The app lands in Staging.
3. **Connections.** New connection for each:
   - Modbus TCP, name `PLC`: host `127.0.0.1`, the port from step 1. Test: it works.
   - REST API, name `Service desk`: the base URL of your business system, no authentication. Allow writes.
4. **Channel.** Notifications, Add a channel, Telegram (or Discord), name `Ops chat`. Test channel, Save, then Send a test message: it arrives in the chat, and the record below shows it as Sent.
5. **Device.** Devices, New asset `Chiller 1`. Add a data point `Supply temperature` through `PLC`: operation `read_registers`, table `holding`, address `2`, count `2`, data type `f32`, value path `/values/0`, unit `degC`. Read it: 24.5.
6. **Workflow.** Workflows, New workflow `Too warm`, and paste:

   ```json
   {
     "start": "read",
     "nodes": {
       "read": { "type": "read_point", "asset": "Chiller 1", "data_point": "Supply temperature", "next": "check" },
       "check": { "type": "condition", "left": { "$ref": "/read/value" }, "op": "gt", "right": { "$ref": "/input/limit" }, "then": "ticket" },
       "ticket": { "type": "call", "connection": "Service desk", "operation": "send",
                   "input": { "method": "POST", "path": "/tickets", "body": { "temperature": { "$ref": "/read/value" } } },
                   "next": "tell" },
       "tell": { "type": "notify", "channel": "Ops chat",
                 "text": "Chiller 1 is at {{/read/value}} {{/read/unit}}, above {{/input/limit}}. A ticket was opened." }
     }
   }
   ```

   The flow draws beside the JSON. Save.
7. **Run under the limit.** Run in Staging with `{"limit": 30}`. The run ends at the check; nothing is sent.
8. **Run over it.** Run with `{"limit": 20}`. Four steps succeed, the business system got one ticket with an `Idempotency-Key` that names the run, and the chat got the message.
9. **Look back.** Runs shows both runs; open one to see each step's input and output. Notifications shows the message with a link to the run that sent it.
10. **Another organization.** Create a second organization from the start page. Its Staging has no connections, devices, runs or messages, and the ids of the first organization answer `404` there. `api_slice.rs` checks this with two separate users.

## An edge runtime (optional)

The same device can be read by a runtime that sits next to it and sends the readings in.

1. Make a signing key once, and start the service with it: `cargo run -p control-api -- signing-key > signing.key`, then set `SIGNING_KEY_FILE=signing.key`. Without it, enrolment answers `503`.
2. Open Runtimes, Add a runtime `Boiler room`. The screen shows a command: copy it. It works once.
3. On the device (here, another terminal): `cargo run -p edge-runtime --bin axtrelia-edge -- enrol --control http://127.0.0.1:20081 --token <token>`, then `... -- run`. Keep `AXTRELIA_EDGE_DIR` set to the same folder for both so the key and the buffer are found again.
4. In a few seconds the card says Online. Recent readings shows `Supply temperature 24.5`.
5. Stop the service, wait for two rounds, start it again: the readings made meanwhile arrive, none twice. `axtrelia-edge status` shows what waits.

## What to say about it

- Devices are only read. The workflow cannot write to the PLC, whatever it says.
- The business system and the chat are told once per run even if the worker dies and the run is picked up again: the ticket carries a key, and a message that already went out is not sent again.
- Credentials (the bot token or webhook address) are stored encrypted and never come back in an answer.
