// Media detection in background.js and popup.js, run against a fake browser:
// `node --test browser-extension/tests/` (no npm dependencies).
"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const L = require("../lib.js");

function event() {
  const listeners = [];
  return {
    addListener: (f) => listeners.push(f),
    fire: (...args) => listeners.forEach((f) => f(...args)),
  };
}

// Run an extension script with `chrome` and `extra` as its globals.
function load(file, chrome, extra) {
  const code = fs.readFileSync(path.join(__dirname, "..", file), "utf8");
  const globals = { chrome, KGetLib: L, console, setTimeout: () => 0, clearTimeout() {}, ...extra };
  vm.runInNewContext(code, globals, { filename: file });
}

// Objects made by the script belong to another realm, which strict equality
// tells apart: compare copies.
const plain = (value) => JSON.parse(JSON.stringify(value));

// Let the promise chains started so far finish.
const settle = () => new Promise((resolve) => setImmediate(resolve));

function fakeBackground({ registered = [], detectMedia = true, session = {} } = {}) {
  const calls = [];
  const connected = event();
  const chrome = {
    runtime: {
      id: "me",
      onInstalled: event(),
      onStartup: event(),
      onMessage: event(),
      onConnect: connected,
      connectNative: () => ({ postMessage() {}, disconnect() {}, onMessage: event(), onDisconnect: event() }),
    },
    contextMenus: { onClicked: event() },
    permissions: { contains: async () => true, onAdded: event(), onRemoved: event() },
    scripting: {
      getRegisteredContentScripts: async () => registered,
      registerContentScripts: async (s) => calls.push(["register", s]),
      updateContentScripts: async (s) => calls.push(["update", s]),
      unregisterContentScripts: async (f) => calls.push(["unregister", f.ids]),
    },
    storage: {
      onChanged: event(),
      local: { get: async () => ({ detectMedia }) },
      session: {
        get: async (key) => (key === null ? { ...session } : { [key]: session[key] }),
        remove: async (keys) => [].concat(keys).forEach((k) => delete session[k]),
      },
    },
    tabs: { onUpdated: event(), onRemoved: event(), query: async () => [{ id: 7 }] },
  };
  load("background.js", chrome);
  return { calls, connected, session };
}

test("the media script is registered when missing", async () => {
  const { calls } = fakeBackground();
  await settle();
  assert.deepEqual(plain(calls), [["register", [L.MEDIA_SCRIPT]]]);
});

test("an outdated media script is updated", async () => {
  const { calls } = fakeBackground({ registered: [{ ...L.MEDIA_SCRIPT, js: ["old.js"] }] });
  await settle();
  assert.deepEqual(plain(calls), [["update", [L.MEDIA_SCRIPT]]]);
});

test("a current media script is left alone, whatever fields the browser adds", async () => {
  const { calls } = fakeBackground({ registered: [{ ...L.MEDIA_SCRIPT, world: "ISOLATED" }] });
  await settle();
  assert.deepEqual(plain(calls), []);
});

test("turning detection off removes the media script and the lists", async () => {
  const session = { "media:7": L.emptyMedia("https://x/"), other: 1 };
  const { calls } = fakeBackground({ registered: [L.MEDIA_SCRIPT], detectMedia: false, session });
  await settle();
  assert.deepEqual(plain(calls), [["unregister", [L.MEDIA_SCRIPT.id]]]);
  assert.deepEqual(session, { other: 1 });
});

test("the background answers with the active tab's list", async () => {
  const items = [{ url: "https://x/a.mp4" }];
  const { connected } = fakeBackground({ session: { "media:7": { page: "https://x/", items } } });
  const replies = [];
  const port = { name: "popup", postMessage: (m) => replies.push(m), onMessage: event(), onDisconnect: event() };
  connected.fire(port);
  port.onMessage.fire({ type: "get_detected_media" });
  await settle();
  const reply = replies.find((m) => m.request === "get_detected_media");
  assert.equal(reply.ok, true);
  assert.equal(reply.result.tab, 7);
  assert.deepEqual(reply.result.media, items);
});

test("the popup reads the media list on opening and on changes, not on progress", () => {
  const sent = [];
  const port = { postMessage: (m) => sent.push(m.type), onMessage: event() };
  const changed = event();
  const element = () => ({ addEventListener() {}, appendChild() {} });
  const elements = {};
  const document = {
    getElementById: (id) => (elements[id] = elements[id] || element()),
    createElement: element,
  };
  load("popup.js", { runtime: { connect: () => port }, storage: { onChanged: changed } }, { document });
  assert.deepEqual(sent, ["get_detected_media"], "on opening");

  // Before the answer the tab is unknown: a change to any list counts.
  changed.fire({ "media:7": {} }, "session");
  assert.equal(sent.length, 2);
  const media = [{ url: "https://x/a.mp4", title: "Page" }];
  port.onMessage.fire({ type: "result", request: "get_detected_media", ok: true, result: { tab: 7, media } });
  assert.equal(elements["media-panel"].hidden, false);

  for (let percent = 0; percent < 100; percent++) {
    const job = { id: 1, state: "running", progress: { percent } };
    port.onMessage.fire({ type: "state", status: { state: "connected" }, jobs: [job] });
  }
  changed.fire({ "media:8": {} }, "session");
  changed.fire({ detectMedia: {} }, "local");
  assert.equal(sent.length, 2, "progress, other tabs and settings do not read the list");

  changed.fire({ "media:7": {} }, "session");
  assert.equal(sent.length, 3, "a change to this tab's list does");
});
