// Starts the control API for the browser tests, against the services of compose.yaml:
//   docker compose --profile idp up -d --wait
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const state = join(root, "frontend", "e2e", ".state");
const issuer = "http://127.0.0.1:20054/realms/axtrelia-dev";

const env = {
  ...process.env,
  MIGRATION_DATABASE_URL: "postgres://postgres:postgres@127.0.0.1:20052/axtrelia",
  DATABASE_URL: "postgres://axtrelia_user:axtrelia_dev@127.0.0.1:20052/axtrelia",
  AUTH_ISSUER: issuer,
  AUTH_AUDIENCE: "axtrelia-api",
  AUTH_JWKS_FILE: join(state, "jwks.json"),
  SECRET_KEY_FILE: join(state, "secrets.key"),
  // Signs the bundles that edge runtimes are given.
  SIGNING_KEY_FILE: join(state, "signing.key"),
  // The connection test reaches a stub on this machine's private address.
  ALLOW_PRIVATE_EGRESS: "true",
  // Telegram is a stand-in the browser test starts on this address.
  TELEGRAM_API_ADDR: "127.0.0.1:20090",
};

const cargo = ["run", "--quiet", "-p", "control-api", "--"];

function run(args) {
  const done = spawnSync("cargo", [...cargo, ...args], {
    cwd: root,
    env,
    encoding: "utf-8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (done.status !== 0) {
    process.stderr.write(done.stdout ?? "");
    throw new Error(`control-api ${args[0]} failed`);
  }
  return done.stdout;
}

mkdirSync(state, { recursive: true });
const jwks = await fetch(`${issuer}/protocol/openid-connect/certs`);
if (!jwks.ok) throw new Error(`the identity provider answered ${jwks.status}`);
writeFileSync(env.AUTH_JWKS_FILE, await jwks.text());
if (!existsSync(env.SECRET_KEY_FILE)) {
  writeFileSync(env.SECRET_KEY_FILE, run(["keygen", "e2e-1"]), { mode: 0o600 });
}
if (!existsSync(env.SIGNING_KEY_FILE)) {
  writeFileSync(env.SIGNING_KEY_FILE, run(["signing-key"]), { mode: 0o600 });
}
run(["migrate"]);

const server = spawn("cargo", [...cargo, "serve"], { cwd: root, env, stdio: "inherit" });
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => server.kill(signal));
server.on("exit", (code) => process.exit(code ?? 1));
