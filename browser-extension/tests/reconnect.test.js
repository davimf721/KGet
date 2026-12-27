// An update of KGet ends `kget native-host` while the browser is open (on
// Windows the installer stops every kget). background.js has to start it
// again by itself at the next request. `node --test browser-extension/tests/`
"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const L = require("../lib.js");

const file = path.join(__dirname, "..", "background.js");

function event() {
  const listeners = [];
  return { addListener: (f) => listeners.push(f), fire: (...args) => listeners.map((f) => f(...args)) };
}

// Any browser function the test does not care about: does nothing, and has
// events that never fire.
function anything() {
  return new Proxy(function () {}, {
    get: (_, name) => (name === "then" ? undefined : String(name).startsWith("on") ? event() : anything()),
    apply: () => Promise.resolve({}),
  });
}

// background.js in a browser whose native hosts are the test's.
function start() {
  const hosts = [];
  const runtime = {
    id: "x",
    lastError: null,
    onInstalled: event(),
    onStartup: event(),
    onMessage: event(),
    onConnect: event(),
    connectNative(name) {
      assert.equal(name, L.HOST_NAME);
      const host = { received: [], onMessage: event(), onDisconnect: event(), disconnect() {} };
      host.postMessage = (msg) => {
        assert.ok(!host.gone, "a message to a host that is gone");
        host.received.push(msg);
        if (host.silent) return;
        const result = msg.type === "list" ? { jobs: [] } : { host: hosts.indexOf(host), id: 1, state: "queued" };
        queueMicrotask(() => host.onMessage.fire({ id: msg.id, ok: true, result }));
      };
      // What the browser does when the process of the host ends.
      host.end = () => {
        host.gone = true;
        runtime.lastError = { message: "Native host has exited." };
        host.onDisconnect.fire(host);
        runtime.lastError = null;
      };
      hosts.push(host);
      return host;
    },
  };
  const storage = {
    onChanged: event(),
    local: { get: async () => ({}) },
    session: { get: async () => ({}), remove: async () => {} },
  };
  const chrome = new Proxy({ runtime, storage }, { get: (known, name) => known[name] || anything() });
  // Timers would keep the test alive for 30 s.
  const globals = { chrome, KGetLib: L, console, URL, queueMicrotask, setTimeout: () => 0, clearTimeout() {} };
  vm.runInNewContext(fs.readFileSync(file, "utf8"), globals, { filename: file });

  const popup = { name: "popup", onDisconnect: event(), onMessage: event(), said: [] };
  popup.postMessage = (msg) => popup.said.push(msg);
  runtime.onConnect.fire(popup);
  const add = async (url) => {
    await Promise.all(popup.onMessage.fire({ type: "add", url }));
    return popup.said.filter((m) => m.type === "result").pop();
  };
  const state = () => popup.said.filter((m) => m.type === "state").pop().status.state;
  return { hosts, add, state };
}

test("a host that ended is started again by the next request", async () => {
  const { hosts, add, state } = start();
  const first = await add("https://example.com/a.iso");
  assert.ok(first.ok, first.error);
  assert.equal(first.result.host, 0);

  hosts[0].end();
  assert.equal(state(), "error");
  assert.equal(hosts.length, 1);

  const second = await add("https://example.com/b.iso");
  assert.ok(second.ok, second.error);
  assert.equal(second.result.host, 1);
  assert.equal(state(), "connected");
  // It follows the downloads again too.
  assert.deepEqual(hosts[1].received.map((m) => m.type).sort(), ["download", "list", "subscribe"]);
});

test("a request the host left without an answer fails at once", async () => {
  const { hosts, add } = start();
  await add("https://example.com/a.iso");
  hosts[0].silent = true;
  const waiting = add("https://example.com/b.iso");
  await new Promise((done) => setTimeout(done, 20));
  hosts[0].end();
  const reply = await waiting;
  assert.equal(reply.ok, false);
  assert.match(reply.error, /exited/);
});
