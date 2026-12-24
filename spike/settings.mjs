#!/usr/bin/env node
// Change the settings on the dashboard like a person would, and check that skylight does what they say.
// usage: hidden.sh settings.mjs
import { execFileSync, spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { PAIRED, startBrowser, wait } from "./drive.mjs";

if (!process.env.XDG_RUNTIME_DIR.startsWith("/tmp/sky-")) throw new Error("run this with hidden.sh, or it turns your screens off");
const here = dirname(fileURLToPath(import.meta.url));
const port = 48138;
const address = process.env.ADDRESS ?? "127.0.0.1";
const page = `https://${address}:${port}/`;
const hyprctl = (...args) => execFileSync("hyprctl", args, { timeout: 5000 }).toString();
const screens = () => JSON.parse(hyprctl("-j", "monitors", "all")).filter((m) => !m.disabled).map((m) => `${m.name} ${m.scale}`).join();
const isLocked = () => hyprctl("locked").trim() === "true";

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? "ok    " : "FAILED"} ${what}${ok ? "" : `\n         got  ${JSON.stringify(got)}\n         want ${JSON.stringify(want)}`}`);
};
const until = async (what, limit, done) => {
  const start = performance.now();
  while (performance.now() < start + limit) {
    if (await done()) return console.log(`ok     ${what} (${((performance.now() - start) / 1000).toFixed(1)} s)`);
    await wait(50);
  }
  failed++;
  console.log(`FAILED ${what} within ${limit / 1000} s: screens ${screens()}, ${isLocked() ? "" : "not "}locked`);
};

const LOCKER = `qs -p ${join(here, "lock.qml")}`;
const host = spawn(join(here, "../target/release/skylight"), ["serve", "virtual", `${address}:${port}`], { stdio: "ignore", env: { ...process.env, LOCKER } });
let viewer;
try {
  await wait(1000);
  viewer = await startBrowser({ isPaired: false });
  await viewer.before(PAIRED);
  const isShown = (id) => viewer.evaluate(`!document.getElementById("${id}").hidden && !document.getElementById("dashboard").hidden`);
  const click = (selector) => viewer.evaluate(`void document.querySelector(${JSON.stringify(selector)}).click()`, true);
  const choose = (name, value) => viewer.evaluate(`void ((field) => { field.value = "${value}"; field.dispatchEvent(new Event("change", { bubbles: true })); })(document.querySelector("[name=${name}]"))`);
  const shown = () => viewer.evaluate(`Object.fromEntries([...document.querySelectorAll("#host-settings [name]")].map((f) => [f.name, f.type === "checkbox" ? f.checked : Number(f.value)]))`);
  const saved = () => JSON.parse(readFileSync(join(process.env.XDG_DATA_HOME, "skylight/settings.json")));
  const request = (method, path, body, secret = "spike") => viewer.evaluate(`fetch("/api/${path}", { method: "${method}", headers: { "content-type": "application/json", authorization: "Bearer ${secret}" }, body: ${JSON.stringify(JSON.stringify(body))} }).then((a) => a.status)`);

  await viewer.resize(1280, 800, 1);
  const before = screens();
  await viewer.open(page);
  await until("the dashboard is there", 5000, () => isShown("home"));
  await click("#open-settings");
  check("the settings open", await isShown("settings"), true);
  check("as usual at first", await shown(), { lock: true, wait: 10, silence: true, pairing: true });
  check("the locking settings name the computer", await viewer.evaluate(`[...document.querySelectorAll("#host-settings bdi")].map((name) => name.textContent === document.getElementById("host").textContent)`), [true, true]);
  await click("[name=lock]");
  await click("[name=pairing]"); // at once, so these must not overtake each other
  await until("the computer saves its own", 3000, () => { try { return !saved().lock && !saved().pairing; } catch { return false; } });
  for (const name of ["fullscreen", "sound", "clipboard", "stats"]) await click(`[name=${name}]`);
  await choose("wait", 30);
  await until("and the wait", 3000, () => saved().wait === 30);
  await choose("scale", 2);
  await choose("most", 5);

  await viewer.open("about:blank");
  await viewer.open(page + "#settings");
  await until("the address leads back to the settings", 5000, () => isShown("settings"));
  const wanted = { lock: false, wait: 30, silence: true, pairing: false };
  check("the computer's are still there", await shown(), wanted);
  check("this device's as well", await viewer.evaluate(`JSON.parse(localStorage.getItem("skylight-settings"))`), { fullscreen: false, sound: false, clipboard: false, scale: 2, most: 5, stats: false });

  check("only paired devices change them", await request("PUT", "settings", wanted, "wrong"), 401);
  check("not to a wait that is too short", await request("PUT", "settings", { ...wanted, wait: 0 }), 400);
  check("nor to something unknown", await request("PUT", "settings", { ...wanted, more: 1 }), 422);
  check("nothing of that was saved", saved(), wanted);
  check("no code for new devices", await request("POST", "code", {}, "wrong"), 403);
  check("nor a new device", await request("POST", "devices", { code: "123456", name: "x" }, "wrong"), 403);

  await click("#close-settings");
  await until("back on the dashboard", 1000, () => isShown("home"));
  check("which says what happens", await viewer.evaluate(`document.getElementById("virtual").textContent`), "The computer's own screens are off while you watch. Half a minute after you leave, they come back on, unlocked.");
  await click("#start");
  await until("the stream starts", 8000, () => viewer.evaluate(`!document.getElementById("player").inert && document.getElementById("message").textContent === ""`));
  await wait(1500);
  check("not in full screen", await viewer.evaluate("!!document.fullscreenElement"), false);
  check("with larger text", screens(), "SKYLIGHT 2");
  check("within the limit", await viewer.evaluate("Math.max(...skylight.samples.map((s) => s.bitrate))"), 5000);
  check("without sound and measurements", await viewer.evaluate(`[skylight.sound ?? null, document.getElementById("stats").checkVisibility(), document.getElementById("sound").hidden]`), [null, false, true]);
  check("the clipboards stay apart", await viewer.evaluate(`((clipboard, said = []) => {
    clipboard.say = (line) => said.push(line);
    clipboard.toHost("from here");
    clipboard.fromHost("from there");
    return [said, clipboard.waiting];
  })(skylight.clipboard)`), [[], null]);
  await click("#stop");
  await wait(25000);
  check("the screens stay off for the chosen time", screens(), "SKYLIGHT 2");
  await until("they are back after it", 9000, () => screens() === before);
  await wait(1500);
  check("and not locked", isLocked(), false);

  host.kill("SIGKILL");
  await click("#open-settings");
  await until("without the computer, its settings are off", 14000, () => viewer.evaluate(`document.getElementById("host-settings").disabled && /does not answer/.test(document.getElementById("settings-problem").textContent)`));
  check("those of this device are not", await viewer.evaluate(`document.getElementById("device-settings").disabled`), false);
} catch (error) {
  failed++;
  console.log("FAILED", error.stack);
} finally {
  await viewer?.close();
  host.kill("SIGKILL");
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
