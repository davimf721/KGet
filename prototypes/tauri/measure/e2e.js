// Clicks through the real page: add, progress, pause, resume to the end,
// cancel, remove, and an error. Run by e2e.py with KGET_PROTO_SCRIPT.
(async () => {
  const log = [];
  const base = "http://127.0.0.1:18128";
  const card = (name) => [...document.querySelectorAll("#jobs li")].find((li) => li.querySelector(".name").textContent.startsWith(name));
  const state = (name) => card(name)?.querySelector(".state").textContent;
  const until = async (what, ok) => {
    const t0 = Date.now();
    while (!ok()) {
      if (Date.now() - t0 > 20000) throw new Error(`waited 20 s for: ${what}; page: ${document.querySelector("#jobs").innerText} ${document.querySelector("#error").textContent}`);
      await new Promise((r) => setTimeout(r, 50));
    }
    log.push(`ok: ${what}`);
  };
  const add = (path, turbo = true) => {
    document.querySelector("#turbo").checked = turbo;
    document.querySelector("#url").value = `${base}/${path}`;
    document.querySelector("#add button").click();
  };
  const press = (name, label) => [...card(name).querySelectorAll("button")].find((b) => b.textContent === label).click();
  const value = (name) => card(name)?.querySelector("progress").value ?? 0;
  try {
    // Never the user's real download folder.
    if (!document.querySelector("#folder").textContent.includes("kget-e2e-")) throw new Error("not the test folder");
    add("slow.bin");
    await until("the download runs and shows progress", () => state("slow.bin") === "Running" && value("slow.bin") > 5);
    press("slow.bin", "Pause");
    await until("it pauses", () => state("slow.bin") === "Paused");
    const at = value("slow.bin");
    await new Promise((r) => setTimeout(r, 1000));
    if (value("slow.bin") !== at) throw new Error("progress moved while paused");
    press("slow.bin", "Resume");
    await until("it resumes and completes", () => state("slow.bin") === "Completed");
    add("other.bin");
    await until("a second download runs", () => state("other.bin") === "Running" && value("other.bin") > 0);
    press("other.bin", "Cancel");
    await until("it is cancelled", () => state("other.bin") === "Cancelled");
    press("other.bin", "Remove");
    await until("it leaves the list", () => !card("other.bin"));
    add("missing.bin", false);
    await until("a missing file fails with its reason", () => state("missing.bin") === "Failed" && /404/.test(card("missing.bin").innerText));
    window.__TAURI__.core.invoke("checked", { report: log.join("\n") + "\nRESULT e2e ok", ok: true });
  } catch (e) {
    window.__TAURI__.core.invoke("checked", { report: `${log.join("\n")}\nFAILED: ${e.message}`, ok: false });
  }
})();
