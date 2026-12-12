import { createServer } from "node:https";
import { spawn, execFileSync } from "node:child_process";
import {
  renameSync,
  mkdtempSync,
  writeFileSync,
  readFileSync,
  rmSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { once } from "node:events";
import assert from "node:assert/strict";
import { setTimeout as sleep } from "node:timers/promises";
const tmp = mkdtempSync(tmpdir() + "/relay-"),
  data = tmp + "/data",
  bin = process.env.BIN || "target/debug/relay",
  bind = "127.0.0.1:19879";
let child,
  token = "";
const crt = tmp + "/server.crt",
  key = tmp + "/server.key";
execFileSync(
  "openssl",
  [
    "req",
    "-x509",
    "-newkey",
    "rsa:2048",
    "-nodes",
    "-days",
    "1",
    "-keyout",
    key,
    "-out",
    crt,
    "-subj",
    "/CN=localhost",
    "-addext",
    "subjectAltName=IP:127.0.0.1",
    "-addext",
    "basicConstraints=critical,CA:FALSE",
  ],
  { stdio: "ignore" },
);
process.env.RELAY_CA_FILE = crt;
const received = [];
const sink = createServer(
  { key: readFileSync(key), cert: readFileSync(crt) },
  async (req, res) => {
    let body = "";
    for await (const part of req) body += part;
    received.push({ body, headers: req.headers });
    if (body === "interrupt") req.socket.destroy();
    else res.end("received");
  },
);
sink.listen(0, "127.0.0.1");
await once(sink, "listening");
process.env.RELAY_ENDPOINTS = tmp + "/endpoints";
process.env.RELAY_KEY_FILE = tmp + "/key";
writeFileSync(
  process.env.RELAY_ENDPOINTS,
  JSON.stringify({ test: "https://127.0.0.1:" + sink.address().port + "/" }),
);
writeFileSync(
  process.env.RELAY_KEY_FILE,
  crypto.getRandomValues(new Uint8Array(32)),
);
function cli(...args) {
  return JSON.parse(execFileSync(bin, ["--data", data, ...args]));
}
async function request(path, body, status = 200) {
  const raw = Buffer.isBuffer(body);
  const response = await fetch("http://" + bind + "/api/v1/" + path, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      authorization: "Bearer " + token,
      "content-type": raw ? "application/octet-stream" : "application/json",
      "idempotency-key": path,
    },
    body: raw ? body : JSON.stringify(body),
  });
  const val = await response.json();
  assert.equal(response.status, status, JSON.stringify(val.error));
  return val;
}
async function wait(f) {
  for (let i = 0; i < 160; i++) {
    if (await f()) return;
    await sleep(100);
  }
  throw Error("Timeout " + f);
}
async function start() {
  const now = performance.now();
  child = spawn(bin, ["--data", data, "serve", "--bind", bind], {
    stdio: "inherit",
  });
  await wait(async () => {
    assert.equal(child.exitCode, null);
    return request("health").catch(() => false);
  });
  console.log(
    "startup including polling ms",
    Math.round(performance.now() - now),
  );
}
async function stop(sig = "SIGTERM") {
  child.kill(sig);
  await once(child, "exit");
}
try {
  await start();
  await request("jobs", undefined, 401);
  const credentials = { username: "test", password: crypto.randomUUID() };
  token = (await request("setup", credentials)).token;
  await request("setup", credentials, 400);
  await request("logout", {});
  await request("jobs", undefined, 401);
  token = (await request("login", credentials)).token;
  const viewer = { ...credentials, username: "read", role: "viewer" };
  await request("users", viewer);
  const admin = token;
  token = (await request("login", viewer)).token;
  await request("workflows", {}, 403);
  await request("backups", undefined, 403);
  await request("backups", {}, 403);
  const previous = token;
  const change = {
    username: "read",
    enabled: false,
    role: "viewer",
    revision: 0,
  };
  await request("users/access", change, 403);
  token = admin;
  await request("users/access", { ...change, username: "test" }, 400);
  await request("users/access", change);
  token = previous;
  await request("jobs", undefined, 401);
  await request("login", viewer, 401);
  token = admin;
  await request("users/access", change, 400);
  const replacement = crypto.randomUUID();
  await request("users/access", {
    ...change,
    enabled: true,
    revision: 1,
    password: replacement,
  });
  await request("login", viewer, 401);
  token = (await request("login", { ...viewer, password: replacement })).token;
  await request("jobs");
  token = admin;
  const accounts = await request("users");
  assert.ok(accounts.every((x) => !x.password));
  assert.equal(accounts.find((x) => x.username === "read").revision, 2);
  assert.ok((await request("openapi.json")).paths["/workflows/{id}/run"]);
  const secret = crypto.randomUUID();
  await request("credentials", { name: "test", secret });
  assert.deepEqual(await request("credentials"), [
    { name: "test", configured: true },
  ]);
  assert.ok(!readFileSync(data + "/credentials/test").includes(secret));
  const endpoint = await request("workflows", {
    schema: 1,
    name: "Secure delivery",
    nodes: [{ id: "send", kind: "https", config: { endpoint: "test" } }],
    edges: [],
  });
  await request(
    "workflows/" + endpoint.id + "/publish?revision=stale",
    {},
    400,
  );
  await request(
    "workflows/" + endpoint.id + "/publish?revision=" + endpoint.revision,
    {},
  );
  for (const payload of ["success", "interrupt"]) {
    const sent = await request(
      "workflows/" + endpoint.id + "/run?name=" + payload,
      Buffer.from(payload),
    );
    const expected = payload === "success" ? "completed" : "quarantined";
    await wait(
      async () => (await request("jobs/" + sent.id)).status === expected,
    );
    assert.equal(received.at(-1).body, payload);
    assert.equal(received.at(-1).headers.authorization, "Bearer " + secret);
    if (payload === "interrupt") {
      await request("jobs/" + sent.id + "/retry", {});
      await wait(
        async () => (await request("jobs/" + sent.id)).status === "quarantined",
      );
      assert.equal(received.length, 2);
    }
  }
  const receiptFlow = await request("workflows", {
    schema: 1,
    name: "Receipt replay",
    nodes: [
      { id: "send", kind: "https", config: { endpoint: "test" } },
      { id: "reject", kind: "extension", config: { extension: "csv" } },
    ],
    edges: [{ from: "send", to: "reject" }],
  });
  await request("workflows/" + receiptFlow.id + "/publish", {});
  const onceOnly = await request(
    "workflows/" + receiptFlow.id + "/run?name=single.txt",
    Buffer.from("deliver-once"),
  );
  for (const attempt of [1, 2]) {
    if (attempt === 2) await request("jobs/" + onceOnly.id + "/retry", {});
    await wait(async () => {
      const row = await request("jobs/" + onceOnly.id);
      return row.attempt === attempt && row.status === "quarantined";
    });
    const row = await request("jobs/" + onceOnly.id);
    assert.ok(
      row.steps.some(
        (step) =>
          step.attempt === attempt &&
          step.node === "send" &&
          step.status === "completed",
      ),
    );
    assert.equal(
      received.filter((item) => item.body === "deliver-once").length,
      1,
    );
  }
  const transient = await request("workflows", {
    schema: 1,
    name: "Deadline",
    attempts: 2,
    nodes: [{ id: "wait", kind: "delay", timeout: 1, config: { seconds: 4 } }],
    edges: [],
  });
  await request("workflows/" + transient.id + "/publish", {});
  const slow = await request(
    "workflows/" + transient.id + "/run?name=delay",
    Buffer.from("time"),
  );
  await wait(
    async () => (await request("jobs/" + slow.id)).status === "retry_scheduled",
  );
  await wait(
    async () => (await request("jobs/" + slow.id)).status === "failed",
  );
  assert.equal((await request("jobs/" + slow.id)).attempt, 2);
  // Kill after conversion and before delivery. Only the unfinished delay should rerun.
  const resumeFlow = await request("workflows", {
    schema: 1,
    name: "Checkpoint recovery",
    nodes: [
      { id: "count", kind: "line_count" },
      { id: "convert", kind: "csv_to_json" },
      { id: "wait", kind: "delay", config: { seconds: 2 } },
      {
        id: "publish",
        kind: "deliver",
        config: { folder: "resume", filename: "{lines}-{name}" },
      },
    ],
    edges: [
      { from: "count", to: "convert" },
      { from: "convert", to: "wait" },
      { from: "wait", to: "publish" },
    ],
  });
  await request("workflows/" + resumeFlow.id + "/publish", {});
  const converted = await request(
    "workflows/" + resumeFlow.id + "/run?name=items.csv",
    Buffer.from("sku\nblue\n"),
  );
  const inspectConversion = () => request("jobs/" + converted.id);
  await wait(async () =>
    (await inspectConversion()).steps.some(
      (s) => s.node === "wait" && s.status === "running",
    ),
  );
  const beforeCrash = await inspectConversion();
  assert.equal(beforeCrash.outputs.length, 1);
  await stop("SIGKILL");
  await start();
  await wait(async () => (await inspectConversion()).status === "completed");
  const afterCrash = await inspectConversion();
  assert.equal(afterCrash.attempt, 2);
  assert.deepEqual(afterCrash.outputs, beforeCrash.outputs);
  assert.equal(
    afterCrash.steps.filter(
      (s) => s.node === "convert" && s.status === "running",
    ).length,
    1,
  );
  assert.deepEqual(
    JSON.parse(readFileSync(data + "/outbox/resume/2-items.json", "utf8")),
    [{ sku: "blue" }],
  );
  const flow = {
    schema: 1,
    name: "Lifecycle",
    source: "receive",
    nodes: [
      { id: "a", kind: "extension", config: { extension: "txt" } },
      { id: "b", kind: "delay", config: { seconds: 2 } },
      { id: "c", kind: "deliver", config: { folder: "ok" } },
    ],
    edges: [
      { from: "a", to: "b" },
      { from: "b", to: "c" },
    ],
  };
  const { id } = await request("workflows", flow);
  await request("workflows/" + id + "/publish", {});
  const hook = await request("workflows/" + id + "/hooks", {});
  token = hook.token;
  await request("jobs", undefined, 401);
  const hookPath = "hooks/" + hook.id + "?name=hook.txt";
  const hookJob = await request(hookPath, Buffer.from("via hook"));
  assert.deepEqual(await request(hookPath, Buffer.from("via hook")), hookJob);
  token = admin;
  assert.ok((await request("hooks")).every((x) => !x.token && !x.hash));
  const revoked = await fetch("http://" + bind + "/api/v1/hooks/" + hook.id, {
    method: "DELETE",
    headers: { authorization: "Bearer " + admin },
  });
  assert.equal(revoked.status, 200);
  token = hook.token;
  await request(hookPath, Buffer.from("via hook"), 401);
  token = admin;
  await wait(
    async () => (await request("jobs/" + hookJob.id)).status === "completed",
  );
  const run = (name) =>
    request("workflows/" + id + "/run?name=" + name, Buffer.from("data"));
  const job = await run("one.txt");
  assert.deepEqual(await run("one.txt"), job);
  await wait(
    async () => (await request("jobs/" + job.id)).status === "running",
  );
  await request("backups", {}, 400);
  await stop("SIGKILL");
  await start();
  const bad = await run("bad.csv");
  await wait(() => existsSync(data + "/inbox/receive"));
  writeFileSync(data + "/inbox/receive/two.txt", "automatic");
  await wait(
    async () => (await request("jobs/" + bad.id)).status === "quarantined",
  );
  await wait(
    async () => (await request("jobs/" + job.id)).status === "completed",
  );
  assert.equal(readFileSync(data + "/outbox/ok/one.txt", "utf8"), "data");
  await wait(() => existsSync(data + "/outbox/ok/two.txt"));
  assert.equal(readFileSync(data + "/outbox/ok/two.txt", "utf8"), "automatic");
  await request(
    "workflows/" + id + "/run?name=..%2Fescape",
    Buffer.from("data"),
    400,
  );
  const retry = await run("retry.txt");
  await wait(
    async () => (await request("jobs/" + retry.id)).status === "running",
  );
  renameSync(data + "/outbox/ok", data + "/outbox/old");
  writeFileSync(data + "/outbox/ok", "block destination");
  // A regular file in place of a directory is a permanent unsafe path.
  await wait(
    async () => (await request("jobs/" + retry.id)).status === "quarantined",
  );
  renameSync(data + "/outbox/ok", data + "/outbox/block");
  renameSync(data + "/outbox/old", data + "/outbox/ok");
  await request("jobs/" + retry.id + "/retry", {});
  await wait(
    async () => (await request("jobs/" + retry.id)).status === "completed",
  );
  const big = Buffer.alloc(32 * 1024 * 1024, 65),
    before = performance.now();
  await request("workflows/" + id + "/run?name=large.txt", big);
  console.log("32 MiB upload ms", Math.round(performance.now() - before));
  if (existsSync("/proc/" + child.pid + "/status"))
    console.log(
      readFileSync("/proc/" + child.pid + "/status", "utf8").match(
        /VmHWM:.+/,
      )[0],
    );
  await stop();
  const exported = cli("workflow", "export", id);
  writeFileSync(tmp + "/flow.json", JSON.stringify(exported));
  const imported = cli("workflow", "import", tmp + "/flow.json");
  writeFileSync(tmp + "/cli.txt", "cli");
  const queued = cli("workflow", "run", imported.id, tmp + "/cli.txt");
  await start();
  await wait(
    async () => (await request("jobs/" + queued.id)).status === "completed",
  );
  await stop();
  cli("backup", "create", tmp + "/snapshot");
  execFileSync(bin, [
    "--data",
    tmp + "/restore",
    "backup",
    "restore",
    tmp + "/snapshot",
  ]);
  const restored = JSON.parse(
    execFileSync(bin, ["--data", tmp + "/restore", "jobs", "inspect", job.id]),
  );
  assert.equal(restored.status, "completed");
  assert.ok(restored.attempt >= 2);
  console.log("Lifecycle passed");
} finally {
  sink.close();
  if (child && child.exitCode === null && !child.signalCode) child.kill();
  rmSync(tmp, { recursive: true, force: true });
}
