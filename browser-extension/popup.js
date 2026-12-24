"use strict";

const api = globalThis.browser || globalThis.chrome;
const L = globalThis.KGetLib;
const $ = (id) => document.getElementById(id);

let jobs = [];

// ---------------------------------------------------------------------------
// Connection to background.js
// ---------------------------------------------------------------------------

const MAX_RETRIES = 3;
const RETRY_DELAY_MS = 500;
// A connection that ends sooner than this counts as a failed one. The browser
// stops an idle background script much later (30 seconds in Chrome).
const SHORT_CONNECTION_MS = 5000;
const LOST_CONNECTION = "Lost the connection to the extension. Close this window and open it again.";

let port = null; // null while disconnected
let connectedAt = 0;
let reconnects = 0; // in a row, each after a short connection

function connect() {
  connectedAt = Date.now();
  try {
    port = api.runtime.connect({ name: "popup" });
  } catch (_) {
    onDisconnect();
    return;
  }
  port.onMessage.addListener(onMessage);
  port.onDisconnect.addListener(onDisconnect);
  if ($("error").textContent === LOST_CONNECTION) showError("");
  requestMedia();
}

// The browser stopped the background script: connecting starts it again.
function onDisconnect() {
  port = null;
  if (Date.now() - connectedAt >= SHORT_CONNECTION_MS) reconnects = 0;
  if (reconnects >= MAX_RETRIES) {
    showError(LOST_CONNECTION);
    return;
  }
  reconnects += 1;
  if (reconnects === 1) connect();
  else setTimeout(connect, RETRY_DELAY_MS);
}

function send(msg) {
  if (port) port.postMessage(msg);
  else showError(LOST_CONNECTION);
}

function onMessage(msg) {
  if (msg.type === "state") {
    renderStatus(msg.status);
    jobs = msg.jobs || [];
    renderJobs();
  } else if (msg.type === "result" && msg.request === "get_detected_media") {
    onMediaResult(msg);
  } else if (msg.type === "result" && !msg.ok) {
    showError(msg.error);
  } else if (msg.type === "result" && msg.request === "add") {
    $("add-url").value = "";
  }
}

// ---------------------------------------------------------------------------
// Detected media
// ---------------------------------------------------------------------------

// The list is read on connecting and when it changes, not with the state
// messages: those arrive with every progress event.
let mediaTab = null;
let mediaFailures = 0; // in a row

function requestMedia() {
  // While disconnected there is nothing to do: connecting reads the list.
  if (port) port.postMessage({ type: "get_detected_media" });
}

function onMediaResult(msg) {
  if (msg.ok) {
    mediaFailures = 0;
    mediaTab = msg.result.tab;
    renderDetectedMedia(msg.result.media);
  } else if (mediaFailures < MAX_RETRIES) {
    mediaFailures += 1;
    setTimeout(requestMedia, RETRY_DELAY_MS);
  } else {
    showError(msg.error);
  }
}

// The list as last drawn: rebuilding equal rows would swallow clicks on their
// buttons.
let renderedMedia = "";

function renderDetectedMedia(mediaList) {
  const panel = $("media-panel");
  const list = $("media-list");
  if (!panel || !list) return;

  const serialized = JSON.stringify(mediaList || []);
  if (serialized === renderedMedia) return;
  renderedMedia = serialized;

  if (!mediaList || mediaList.length === 0) {
    panel.hidden = true;
    list.textContent = "";
    return;
  }

  panel.hidden = false;
  list.textContent = "";
  for (const item of mediaList) {
    const li = document.createElement("li");
    li.className = "media-item";

    const title = document.createElement("div");
    title.className = "name";
    title.textContent = L.mediaLabel(item);
    title.title = item.url;
    li.appendChild(title);

    const btn = document.createElement("button");
    btn.textContent = "Download";
    btn.className = "small";
    btn.addEventListener("click", () => {
      showError("");
      send({ type: "add", url: item.url, referrer: item.pageUrl });
    });
    li.appendChild(btn);

    list.appendChild(li);
  }
}

function showError(text) {
  const el = $("error");
  el.textContent = text || "";
  el.hidden = !text;
}

function renderStatus(status) {
  const blocked = status.state === "not_installed" || status.state === "forbidden";
  $("not-installed").hidden = !blocked;
  $("add-form").hidden = blocked;
  $("hint").textContent = blocked ? status.message : "";
  if (status.state === "error") showError(status.message);
  else if (status.lastError) showError(status.lastError);
}

function button(label, action, job) {
  const b = document.createElement("button");
  b.textContent = label;
  b.className = "small";
  b.addEventListener("click", () => {
    showError("");
    send({ type: action, job: job.id });
  });
  return b;
}

function renderJobs() {
  const list = $("jobs");
  list.textContent = "";
  const sorted = jobs.slice().sort((a, b) => b.id - a.id);
  $("empty").hidden = sorted.length > 0;
  for (const job of sorted) {
    const li = document.createElement("li");
    li.className = "job state-" + job.state;

    const name = document.createElement("div");
    name.className = "name";
    name.textContent = L.jobName(job);
    name.title = (job.job && job.job.url) || "";
    li.appendChild(name);

    const p = job.progress || {};
    const bar = document.createElement("progress");
    bar.max = 100;
    if (p.percent != null) bar.value = p.percent;
    else if (job.state === "completed") bar.value = 100;
    else bar.removeAttribute("value");
    if (L.isActive(job.state) || job.state === "completed") li.appendChild(bar);

    const meta = document.createElement("div");
    meta.className = "meta";
    const parts = [job.state];
    if (p.bytes) parts.push(L.formatBytes(p.bytes) + (p.total ? " / " + L.formatBytes(p.total) : ""));
    if (job.state === "running" && p.speed_bps) parts.push(L.formatBytes(p.speed_bps) + "/s");
    if (job.state === "running" && p.eta_secs != null) parts.push(L.formatEta(p.eta_secs) + " left");
    if (job.error) parts.push(job.error);
    meta.textContent = parts.join(" · ");
    li.appendChild(meta);

    const actions = document.createElement("div");
    actions.className = "actions";
    if (job.state === "running" || job.state === "queued") actions.appendChild(button("Pause", "pause", job));
    if (job.state === "paused" || job.state === "cancelled" || job.state === "failed") {
      actions.appendChild(button("Resume", "resume", job));
    }
    if (L.isActive(job.state)) actions.appendChild(button("Cancel", "cancel", job));
    if (job.state === "completed") actions.appendChild(button("Open", "open", job));
    if (job.path || (job.job && job.job.output)) actions.appendChild(button("Show in folder", "reveal", job));
    if (!L.isActive(job.state)) actions.appendChild(button("Remove", "remove", job));
    li.appendChild(actions);

    list.appendChild(li);
  }
}

$("add-form").addEventListener("submit", (e) => {
  e.preventDefault();
  showError("");
  send({ type: "add", url: $("add-url").value });
});

$("retry").addEventListener("click", () => send({ type: "retry" }));

$("clear").addEventListener("click", () => {
  for (const job of jobs) {
    if (!L.isActive(job.state)) send({ type: "remove", job: job.id });
  }
});

$("open-options").addEventListener("click", (e) => {
  e.preventDefault();
  api.runtime.openOptionsPage();
});

api.storage.onChanged.addListener((changes, area) => {
  if (L.mediaListChanged(changes, area, mediaTab)) requestMedia();
});

connect();
