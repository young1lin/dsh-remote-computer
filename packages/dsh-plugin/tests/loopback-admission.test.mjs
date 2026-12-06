// packages/dsh-plugin/tests/loopback-admission.test.mjs
// How the gate's loopback requests are admitted: the private header through the connection
// service's authentication registry where DSH has one, else the official cookie the real gate
// library mints from the launch token the connection service hands out (the installed
// 0.2.2-rc.5), checked against a local DSH stand-in.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import { loadModule } from "./bundle.mjs";

const { loopbackAdmission } = await loadModule("src/host/loopback-admission.ts");
const { launchTokenSource } = await loadModule("src/host/launch-token.ts");
const { GATE_HEADER } = await loadModule("src/shared/status.ts");

const recordingLogger = () => {
  const lines = [];
  return { lines, info: (...args) => lines.push(args.join(" ")), warn() {}, error() {}, debug() {} };
};

test("a DSH with an authentication registry gets the private header, and the provider is registered once", async () => {
  const log = recordingLogger();
  const registered = [];
  let withdrawn = 0;
  const ctx = {
    logger: () => log,
    connection: {
      authentication: {
        // The real registry answers synchronously with the disposer (authentication.ts:27-34).
        register(provider) {
          registered.push(provider);
          return async () => {
            withdrawn += 1;
          };
        },
      },
      createPeer() {
        return { id: "peer-1", principal: { kind: "owner" } };
      },
    },
  };
  const admission = loopbackAdmission(ctx, "http://127.0.0.1:3010", log);
  assert.match(admission.secret, /^[0-9a-f]{64}$/);
  const headers = {};
  await admission.loopback.decorate(headers);
  assert.equal(headers[GATE_HEADER], admission.secret);
  assert.equal(registered.length, 0, "registering is the plugin's effect, not the constructor's");
  const dispose = admission.register();
  assert.equal(registered.length, 1);
  assert.ok(registered[0].authenticate({ headers: { [GATE_HEADER]: admission.secret } }), "the provider answers the gate's own header");
  await dispose();
  assert.equal(withdrawn, 1);
  assert.equal(log.lines.join("\n").includes("no authentication registry"), false);
});

test("a DSH without a registry (0.2.2-rc.5) gets the official cookie minted from the launch token", async () => {
  const token = "launch-token-" + "t".repeat(30);
  let current = "first";
  const seen = [];
  const dsh = createServer((request, response) => {
    const url = new URL(request.url, "http://127.0.0.1");
    if (url.searchParams.has("token")) {
      seen.push(url.searchParams.get("token"));
      response.writeHead(303, { location: "/", "set-cookie": "dsh-auth-test=" + current + "; Path=/; HttpOnly" });
      response.end();
      return;
    }
    const admitted = String(request.headers.cookie ?? "").includes("dsh-auth-test=" + current);
    response.writeHead(admitted ? 200 : 401, { "content-type": "text/plain" });
    response.end(admitted ? "owner" : "");
  });
  dsh.listen(0, "127.0.0.1");
  await once(dsh, "listening");
  const upstream = "http://127.0.0.1:" + dsh.address().port;
  const log = recordingLogger();
  const ctx = {
    logger: () => log,
    connection: {
      authenticatedUrl: (base) => base + "/?token=" + encodeURIComponent(token),
      createPeer() {
        throw new Error("no registry: no Peer is created");
      },
    },
  };
  try {
    const admission = loopbackAdmission(ctx, upstream, log);
    assert.equal(admission.secret, undefined);
    assert.match(log.lines.join("\n"), /no authentication registry/);
    let headers = {};
    await admission.loopback.decorate(headers);
    assert.deepEqual(seen, [token], "the cookie is minted with the token the connection service named");
    assert.equal((await fetch(upstream + "/api/x", { headers })).status, 200, "the gate's loopback request is admitted as the owner");
    assert.equal(log.lines.join("\n").includes(token), false, "the launch token reaches no log line");
    current = "second";
    assert.equal((await fetch(upstream + "/api/x", { headers })).status, 401, "a stale cookie is refused by DSH");
    admission.loopback.retried = true;
    headers = {};
    await admission.loopback.decorate(headers);
    assert.deepEqual(seen, [token, token], "the gate re-mints once after a stale answer, reading the token again");
    assert.equal((await fetch(upstream + "/api/x", { headers })).status, 200);
    await admission.register();
  } finally {
    dsh.close();
  }
});

test("the token source reads the token parameter again on every call and names no secret when there is none", async () => {
  let token = "one";
  const source = launchTokenSource({ authenticatedUrl: (base) => base + "/?token=" + token }, "http://127.0.0.1:3010");
  assert.equal(await source.token(), "one");
  token = "two";
  assert.equal(await source.token(), "two", "a rotated token is picked up by the next mint");
  const bare = launchTokenSource({ authenticatedUrl: (base) => base + "/" }, "http://127.0.0.1:3010");
  await assert.rejects(bare.token(), (error) => error.message === "the connection service named no launch token");
});
