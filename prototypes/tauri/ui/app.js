"use strict";
// `?demo=empty` and `?demo=jobs` draw made-up data without the engine, for
// layout-check.html.
const demo = new URLSearchParams(location.search).get("demo");
const tauri = demo ? null : window.__TAURI__;
const $ = (id) => document.getElementById(id);
const ACTIVE = ["queued", "running", "verifying", "paused"];
const ACTIONS = {
  queued: ["pause", "cancel"], running: ["pause", "cancel"], verifying: ["cancel"],
  paused: ["resume", "cancel"], cancelled: ["resume", "remove"], failed: ["resume", "remove"],
  completed: ["remove"],
};
const LABELS = { pause: "Pause", resume: "Resume", cancel: "Cancel", remove: "Remove" };
const FILTERS = {
  all: () => true,
  active: (j) => ACTIVE.includes(j.state),
  completed: (j) => j.state === "completed",
  failed: (j) => j.state === "failed" || j.state === "cancelled",
};
let jobs = [];
let filter = "all";
const cards = new Map();

function size(n) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
  return `${n.toFixed(i ? 1 : 0)} ${units[i]}`;
}

function detail(job) {
  if (job.error) return job.error;
  const parts = [job.total ? `${size(job.bytes)} of ${size(job.total)}` : size(job.bytes)];
  if (job.state === "running") {
    if (job.speed_bps) parts.push(`${size(job.speed_bps)}/s`);
    if (job.eta_secs != null) parts.push(`${job.eta_secs} s left`);
  }
  return parts.join(", ");
}

function element(tag, className) {
  const e = document.createElement(tag);
  e.className = className;
  return e;
}

// A card is kept and updated, so focus and hover survive a progress event.
function card(job) {
  let c = cards.get(job.id);
  if (!c) {
    c = { li: element("li", ""), name: element("span", "name"), state: element("span", "state"),
      buttons: element("span", "buttons head"), bar: element("progress", ""), detail: element("div", "detail") };
    const head = element("div", "head");
    head.append(c.name, c.state, c.buttons);
    c.bar.max = 100;
    c.li.append(head, c.bar, c.detail);
    cards.set(job.id, c);
  }
  c.name.textContent = c.name.title = job.name;
  c.bar.setAttribute("aria-label", job.name);
  c.detail.textContent = detail(job);
  c.detail.classList.toggle("bad", Boolean(job.error));
  c.bar.hidden = !ACTIVE.includes(job.state);
  if (job.percent != null) c.bar.value = job.percent;
  else if (job.state === "running") c.bar.removeAttribute("value");
  else c.bar.value = 0;
  if (c.shown !== job.state) {
    c.shown = job.state;
    c.li.className = job.state;
    c.state.textContent = job.state[0].toUpperCase() + job.state.slice(1);
    c.buttons.replaceChildren(...(ACTIONS[job.state] ?? []).map((action) => {
      const b = document.createElement("button");
      b.textContent = LABELS[action];
      b.setAttribute("aria-label", `${LABELS[action]} ${job.name}`);
      b.onclick = () => call("act", { id: job.id, action });
      return b;
    }));
  }
  return c.li;
}

function draw() {
  const shown = jobs.filter(FILTERS[filter]).reverse();
  const list = $("jobs");
  const wanted = shown.map(card);
  if (wanted.length !== list.children.length || wanted.some((li, i) => list.children[i] !== li)) {
    list.replaceChildren(...wanted);
  }
  for (const id of cards.keys()) if (!jobs.some((j) => j.id === id)) cards.delete(id);
  $("empty").hidden = shown.length > 0;
  for (const b of document.querySelectorAll(".filter")) {
    b.setAttribute("aria-current", String(b.dataset.filter === filter));
    b.querySelector("span").textContent = jobs.filter(FILTERS[b.dataset.filter]).length || "";
  }
}

async function call(command, args) {
  try {
    $("error").textContent = "";
    return await tauri.core.invoke(command, args);
  } catch (e) {
    $("error").textContent = String(e);
    return undefined;
  }
}

function begin({ jobs: list, folder, queue }) {
  jobs = list;
  $("folder").textContent = folder;
  $("queue").textContent = `Queue: ${queue}`;
  draw();
}

for (const b of document.querySelectorAll(".filter")) {
  b.onclick = () => { filter = b.dataset.filter; draw(); };
}
$("add").onsubmit = async (event) => {
  event.preventDefault();
  const id = await call("add", { url: $("url").value, turbo: $("turbo").checked, sha256: $("sha256").value });
  if (id !== undefined) $("url").value = $("sha256").value = "";
};

if (demo) {
  const long = "a-very-long-file-name-without-any-space-".repeat(6) + ".iso";
  const states = Object.keys(ACTIONS);
  begin({
    folder: "C:\\Users\\someone\\Downloads\\a folder with a long name", queue: "local",
    jobs: demo === "empty" ? [] : states.map((state, id) => ({
      id, state, name: long, bytes: 5e8, total: 2e9, percent: 25, speed_bps: 1e7, eta_secs: 150,
      error: state === "failed" ? `HTTP 403 from https://cdn.example/${long}` : null,
    })),
  });
} else {
  (async () => {
    await tauri.event.listen("jobs", ({ payload }) => { jobs = payload; draw(); });
    const first = await call("start");
    if (first) begin(first);
    $("url").focus();
    // The window is hidden until now, and a hidden page may get no
    // animation frames, so do not wait for one.
    await call("painted", { metrics: `dpr=${devicePixelRatio} inner=${innerWidth}x${innerHeight}` });
  })();
}
