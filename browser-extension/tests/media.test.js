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

// popup.js with a clock and timers the test moves by hand. `ports` holds every
// connection made; `connectError` makes the next ones fail.
function fakePopup() {
  const popup = { ports: [], timers: [], now: 0, connectError: null, changed: event(), elements: {} };
  const element = () => {
    const clicks = event();
    return { addEventListener: (_, f) => clicks.addListener(f), appendChild() {}, click: () => clicks.fire({}) };
  };
  const document = {
    getElementById: (id) => (popup.elements[id] = popup.elements[id] || element()),
    createElement: element,
  };
  const connect = () => {
    if (popup.connectError) throw popup.connectError;
    const port = { sent: [], open: true, onMessage: event(), onDisconnect: event() };
    port.postMessage = (m) => {
      if (!port.open) throw new Error("Attempting to use a disconnected port object");
      port.sent.push(m.type);
    };
    port.disconnect = () => {
      port.open = false;
      port.onDisconnect.fire(port);
    };
    port.reply = (answer) => port.onMessage.fire({ type: "result", request: "get_detected_media", ...answer });
    popup.ports.push(port);
    return port;
  };
  popup.port = () => popup.ports[popup.ports.length - 1];
  popup.runTimers = () => popup.timers.splice(0).forEach((f) => f());
  load("popup.js", { runtime: { connect }, storage: { onChanged: popup.changed } }, {
    document,
    Date: { now: () => popup.now },
    setTimeout: (f) => popup.timers.push(f),
  });
  return popup;
}

const MEDIA = [{ url: "https://x/a.mp4", title: "Page" }];

test("the popup reads the media list on opening and on changes, not on progress", () => {
  const popup = fakePopup();
  const port = popup.port();
  assert.deepEqual(port.sent, ["get_detected_media"], "on opening");

  // Before the answer the tab is unknown: a change to any list counts.
  popup.changed.fire({ "media:7": {} }, "session");
  assert.equal(port.sent.length, 2);
  port.reply({ ok: true, result: { tab: 7, media: MEDIA } });
  assert.equal(popup.elements["media-panel"].hidden, false);

  for (let percent = 0; percent < 100; percent++) {
    const job = { id: 1, state: "running", progress: { percent } };
    port.onMessage.fire({ type: "state", status: { state: "connected" }, jobs: [job] });
  }
  popup.changed.fire({ "media:8": {} }, "session");
  popup.changed.fire({ detectMedia: {} }, "local");
  assert.equal(port.sent.length, 2, "progress, other tabs and settings do not read the list");

  popup.changed.fire({ "media:7": {} }, "session");
  assert.equal(port.sent.length, 3, "a change to this tab's list does");
});

test("a failed read of the media list is tried again, up to a limit", () => {
  const popup = fakePopup();
  const port = popup.port();
  const fail = { ok: false, error: "no tab" };
  port.reply(fail);
  assert.equal(port.sent.length, 1, "not at once");
  popup.runTimers();
  assert.equal(port.sent.length, 2);
  assert.notEqual(popup.elements.error && popup.elements.error.textContent, "no tab", "not shown yet");
  port.reply({ ok: true, result: { tab: 7, media: MEDIA } });
  assert.equal(popup.elements["media-panel"].hidden, false);

  // A success starts the count again; failing for good ends with the error.
  for (let i = 0; i < 20; i++) {
    port.reply(fail);
    popup.runTimers();
  }
  assert.equal(port.sent.length, 2 + 3);
  assert.equal(popup.elements.error.textContent, "no tab");
});

test("the popup reconnects and reads the list again when the background stops", () => {
  const popup = fakePopup();
  popup.port().reply({ ok: true, result: { tab: 7, media: MEDIA } });
  // Every idle stop comes long after connecting, so none uses up the limit.
  for (let stop = 1; stop <= 10; stop++) {
    popup.now += 30000;
    popup.port().disconnect();
    assert.equal(popup.ports.length, stop + 1);
    assert.deepEqual(popup.port().sent, ["get_detected_media"]);
  }
  popup.changed.fire({ "media:7": {} }, "session");
  assert.equal(popup.port().sent.length, 2, "changes use the new connection");
});

test("the popup gives up when connections keep ending at once", () => {
  const popup = fakePopup();
  for (let i = 0; i < 20; i++) {
    if (popup.port().open) popup.port().disconnect();
    popup.runTimers();
  }
  assert.equal(popup.ports.length, 1 + 3);
  assert.match(popup.elements.error.textContent, /Lost the connection/);
  // Nothing is sent to a closed port, and a click repeats the advice.
  popup.changed.fire({ "media:7": {} }, "session");
  popup.elements.error.textContent = "";
  popup.elements.retry.click();
  assert.match(popup.elements.error.textContent, /open it again/);
});

test("a click between two connections shows a message that reconnecting clears", () => {
  const popup = fakePopup();
  popup.port().disconnect();
  popup.port().disconnect();
  popup.elements.retry.click();
  assert.match(popup.elements.error.textContent, /Lost the connection/);
  popup.runTimers();
  assert.equal(popup.port().open, true);
  assert.equal(popup.elements.error.textContent, "");
});

test("the popup gives up when connecting fails", () => {
  const popup = fakePopup();
  popup.connectError = new Error("Extension context invalidated.");
  popup.port().disconnect();
  for (let i = 0; i < 20; i++) popup.runTimers();
  assert.equal(popup.timers.length, 0);
  assert.match(popup.elements.error.textContent, /Lost the connection/);
});
