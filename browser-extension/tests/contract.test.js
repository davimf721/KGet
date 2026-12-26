// The extension against the messages of `kget native-host`, as listed in
// tests/contract/native-host-v1.json; tests/contract_tests.rs checks the host
// against the same file. `node --test browser-extension/tests/`
"use strict";

const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const L = require("../lib.js");

const file = (...parts) => path.join(__dirname, "..", ...parts);
const contract = JSON.parse(fs.readFileSync(file("..", "tests", "contract", "native-host-v1.json"), "utf8"));
const background = fs.readFileSync(file("background.js"), "utf8");

// The notation is explained in tests/contract/README.md.
function hasType(value, type) {
  if (Array.isArray(type)) return Array.isArray(value) && value.every((v) => hasType(v, type[0]));
  if (type === "int") return Number.isInteger(value);
  if (type === "bool") return typeof value === "boolean";
  return typeof value === type;
}

function assertAccepted(msg) {
  const request = contract.requests[msg.type];
  assert.ok(request, `the host has no "${msg.type}" message`);
  for (const [name, value] of Object.entries(msg)) {
    if (name === "type" || name === "id") continue;
    const type = request.fields[name] || request.fields[name + "?"];
    assert.ok(type, `the host does not read "${name}" in "${msg.type}"`);
    assert.ok(hasType(value, type), `"${name}" is not ${type}`);
  }
  for (const name of Object.keys(request.fields)) {
    assert.ok(name.endsWith("?") || name in msg, `"${msg.type}" needs "${name}"`);
  }
}

test("the examples are accepted, and a wrong message is not", () => {
  for (const [type, request] of Object.entries(contract.requests)) {
    assert.equal(request.example.type, type);
    assertAccepted(request.example);
  }
  assert.throws(() => assertAccepted({ type: "download", url: "u", referer: "x" }));
  assert.throws(() => assertAccepted({ type: "download", url: "u", turbo: "yes" }));
  assert.throws(() => assertAccepted({ type: "pause" }));
  assert.throws(() => assertAccepted({ type: "stop", job: 1 }));
});

test("the download message has only fields the host reads", () => {
  const opts = { filename: "a.iso", referrer: "https://example.com/", cookies: "sid=1" };
  const msg = L.buildDownloadMessage("https://example.com/a.iso", opts, { sendCookies: true, turbo: true });
  assert.deepEqual(Object.keys(msg).sort(), [
    "cookies",
    "filename",
    "referrer",
    "send_cookies",
    "turbo",
    "type",
    "url",
  ]);
  assertAccepted(msg);
  assertAccepted(L.buildDownloadMessage("https://example.com/a.iso", {}, {}));
});

test("background.js sends only messages the host has", () => {
  const sent = [...background.matchAll(/request\(\{ type: "(\w+)" \}\)/g)].map((m) => m[1]);
  assert.deepEqual([...new Set(sent)].sort(), ["list", "subscribe"]);
  for (const type of sent) assertAccepted({ type });
  const actions = JSON.parse(background.match(/const POPUP_ACTIONS = (\[[^\]]*\])/)[1]);
  assert.ok(actions.length > 0);
  assert.match(background, /request\(\{ type: msg\.type, job: msg\.job \}\)/);
  for (const type of actions) assertAccepted({ type, job: 7 });
});

test("background.js knows the messages the host pushes", () => {
  for (const type of ["event", "event_stream_closed"]) {
    assert.ok(contract.messages[type]);
    assert.ok(background.includes(`msg.type === "${type}"`), type);
  }
});

test("applyEvent follows the example events", () => {
  const { job, events } = contract.examples;
  const jobs = { [job.id]: structuredClone(job) };
  assert.equal(L.jobName(jobs[7]), "a.iso");
  assert.ok(L.isActive(jobs[7].state));
  const [running, started, progress, saved, failed, removed] = events.map((push) => push.event);

  jobs[7].state = "queued";
  L.applyEvent(jobs, running);
  assert.equal(jobs[7].state, "running");
  jobs[7].job.output = null;
  L.applyEvent(jobs, started);
  assert.equal(jobs[7].job.output, "/home/ana/Downloads/a.iso");
  L.applyEvent(jobs, progress);
  assert.deepEqual(jobs[7].progress, { bytes: 100, total: 200, percent: 50, speed_bps: 10, eta_secs: 10 });
  L.applyEvent(jobs, saved);
  assert.equal(L.jobName(jobs[7]), "a (1).iso");
  L.applyEvent(jobs, failed);
  assert.equal(jobs[7].state, "failed");
  assert.equal(jobs[7].error, "HTTP error 503");
  L.applyEvent(jobs, removed);
  assert.deepEqual(jobs, {});
});
