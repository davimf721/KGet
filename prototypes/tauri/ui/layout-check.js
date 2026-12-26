"use strict";
// Draws the real page at many window widths and monitor scales, one frame
// each, and reports anything cut at the right, an empty state off centre and
// text below 4.5:1 contrast (WCAG AA). A frame W/S wide has the same CSS
// width as a W px window on a monitor at scale S.
const WIDTHS = [800, 823, 980, 1280, 1530, 1920, 2560];
const SCALES = [1, 1.25, 1.5];

function luminance([r, g, b]) {
  const f = (v) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
}
const rgba = (s) => s.match(/[\d.]+/g).map(Number);

function contrast(win, e) {
  let back = e;
  while (back && (rgba(win.getComputedStyle(back).backgroundColor)[3] ?? 1) === 0) back = back.parentElement;
  const a = luminance(rgba(win.getComputedStyle(e).color));
  const b = luminance(rgba(win.getComputedStyle(back ?? win.document.body).backgroundColor));
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}

function problems(win, demo) {
  const found = [];
  const doc = win.document;
  if (doc.documentElement.scrollWidth > win.innerWidth) found.push("the page scrolls sideways");
  const main = doc.querySelector("main").getBoundingClientRect();
  for (const e of doc.querySelectorAll("main *, nav *")) {
    const r = e.getBoundingClientRect();
    if (!r.width) continue;
    const name = e.id || e.className || e.tagName;
    if (r.right > win.innerWidth + 0.5 || r.left < -0.5) found.push(`${name} ends at ${r.right}`);
    const own = [...e.childNodes].some((n) => n.nodeType === 3 && n.data.trim());
    if (own && contrast(win, e) < 4.5) found.push(`${name} contrast ${contrast(win, e).toFixed(2)}`);
  }
  if (demo === "empty") {
    const r = doc.getElementById("empty").getBoundingClientRect();
    const off = (r.left + r.right) / 2 - (main.left + main.right) / 2;
    if (Math.abs(off) > 1) found.push(`the empty state is ${off} px off centre`);
  }
  return found;
}

(async () => {
  const lines = [];
  let checked = 0;
  for (const scale of SCALES) for (const width of WIDTHS) for (const demo of ["empty", "jobs"]) {
    const frame = document.createElement("iframe");
    frame.style.cssText = "border:0";
    frame.width = Math.floor(width / scale);
    frame.height = 700;
    frame.src = `index.html?demo=${demo}`;
    await new Promise((done) => { frame.onload = done; document.body.append(frame); });
    const root = frame.contentWindow.getComputedStyle(frame.contentDocument.documentElement).fontSize;
    const found = problems(frame.contentWindow, demo);
    checked++;
    if (demo === "empty") lines.push(`${width} px at ${scale * 100}%: ${frame.contentWindow.innerWidth} css px, text ${root}`);
    for (const p of found) lines.push(`  WRONG (${demo}): ${p}`);
    frame.remove();
  }
  const ok = !lines.some((l) => l.includes("WRONG"));
  lines.push(`${checked} layouts, ${matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"}: ${ok ? "all fit" : "PROBLEMS"}`);
  await window.__TAURI__.core.invoke("checked", { report: lines.join("\n"), ok });
})().catch((e) => window.__TAURI__.core.invoke("checked", { report: `layout check failed: ${e}`, ok: false }));
