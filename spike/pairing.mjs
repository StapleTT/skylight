#!/usr/bin/env node
// Pair a browser like a person would, use the dashboard, and try to get around it.
// usage: hidden.sh pairing.mjs [FOLDER FOR SCREENSHOTS]
//        ADDRESS=192.168.1.10 hidden.sh firefox.sh me@laptop pairing.mjs    # 0.0.0.0 to use the computer's name
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, wait } from "./drive.mjs";

const folder = process.env.XDG_RUNTIME_DIR;
if (!folder.startsWith("/tmp/sky-")) throw new Error("run this with hidden.sh, or it turns your screens off");
process.env.NODE_TLS_REJECT_UNAUTHORIZED = "0";
process.removeAllListeners("warning");
const shots = process.argv[2];
const here = dirname(fileURLToPath(import.meta.url));
const data = mkdtempSync(join(folder, "pairing-")); // nobody is paired yet
const port = 48132;
const lock = join(here, "lock.qml");
const LOCKER = `qs -p ${lock}`;
let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? "ok    " : "FAILED"} ${what}${ok ? "" : `\n         got  ${JSON.stringify(got)}\n         want ${JSON.stringify(want)}`}`);
};
const until = async (what, limit, done) => {
  for (const end = performance.now() + limit; performance.now() < end; await wait(50)) if (await done()) return console.log("ok    ", what);
  failed++;
  console.log("FAILED", what, "- the page shows:", await text());
};

let host, viewer;
async function serve() {
  host = spawn(join(here, "../target/release/skylight"), ["serve", "virtual", `${process.env.ADDRESS ?? "127.0.0.1"}:${port}`], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, XDG_DATA_HOME: data, LOCKER } });
  host.said = "";
  for (const out of [host.stdout, host.stderr]) out.on("data", (d) => (host.said += d));
  for (let i = 0; i < 100 && !/open \S+/.test(host.said); i++) await wait(50);
  return host.said.match(/open (\S+)/)[1];
}
const text = () => viewer.evaluate("[...document.querySelectorAll('main section, #player')].find((e) => e.offsetParent !== null || !e.closest('[hidden]') && e.id === 'player' && !e.hidden)?.innerText ?? ''");
const click = (selector) => viewer.evaluate(`void document.querySelector(${JSON.stringify(selector)}).click()`);
const enter = (code) => viewer.evaluate(`void ((i) => { i.value = "${code}"; i.dispatchEvent(new Event("input", { bubbles: true })); i.form.requestSubmit(i.form.querySelector(".primary")); })(document.getElementById("code"))`);
const problem = () => viewer.evaluate("document.getElementById('pairing-problem').textContent");
const codes = () => [...host.said.matchAll(/pairing code: (\d{3} \d{3})/g)].map((m) => m[1]);
const list = () => viewer.evaluate("[...document.querySelectorAll('#devices .name')].map((e) => e.textContent)");
const shoot = async (name, settled = 1200) => {
  if (!shots) return;
  await wait(settled);
  writeFileSync(join(shots, `${name}.png`), Buffer.from(await viewer.screenshot(), "base64"));
};

try {
  const link = await serve();
  const own = process.env.ADDRESS === "0.0.0.0" ? `https://127.0.0.1:${port}/` : link; // not every system finds names ending in .local
  const api = (method, path, { body, type = "application/json", secret } = {}) => fetch(own + "api/" + path, { method, body, headers: { ...(body && { "content-type": type }), ...(secret && { authorization: `Bearer ${secret}` }) } });
  const answer = async (...a) => (await api(...a)).status;

  // Without being paired.
  check("the link has no secret", /^https:\/\/[^/]+\/$/.test(link), true);
  check("nothing without a secret", [await answer("GET", "status"), await answer("GET", "status", { secret: "x" }), await answer("DELETE", "devices/1")], [401, 401, 401]);
  check("other websites cannot show a code", [await answer("POST", "code", { body: "{}", type: "text/plain" }), await answer("POST", "code"), await answer("OPTIONS", "code")], [415, 415, 405]);
  const page = await fetch(own);
  check("no page can be put around it", /frame-ancestors 'none'/.test(page.headers.get("content-security-policy")), true);
  check("no code was shown", codes(), []);

  viewer = await startBrowser({ isPaired: false });
  await viewer.resize(1100, 800, 1);
  await viewer.open(link);
  await until("a new browser is asked to pair", 5000, async () => /Pair this device/.test(await text()));
  const guess = await viewer.evaluate("document.getElementById('name').value");
  check("it suggests a name", /^\w+ on \w+$/.test(guess), true);
  await shoot("pair");
  await click("#ask .primary");
  await until("the computer shows a code", 3000, async () => codes().length === 1 && /Code on the computer/.test(await text()));
  await shoot("code");

  const right = codes()[0], wrong = right === "111 111" ? "222222" : "111111";
  await enter(wrong);
  await until("a wrong code is refused", 3000, async () => /not the code/.test(await problem()));
  await shoot("wrong");
  await enter(right);
  await until("the right one opens the dashboard", 5000, async () => /Ready. Nobody is watching/.test(await text()));
  check("this device is in the list", await list(), [guess]);
  check("a code works once", await answer("POST", "devices", { body: JSON.stringify({ code: right.replace(" ", ""), name: "x" }) }), 403);
  const secret = await viewer.evaluate("localStorage.getItem('skylight')");
  const file = join(data, "skylight/devices.json");
  check("the secret is not on the computer, and the list is private", [readFileSync(file, "utf8").includes(secret), (statSync(file).mode & 0o777).toString(8)], [false, "600"]);

  // The stream.
  const isStreaming = () => viewer.evaluate("!document.getElementById('player').inert && document.getElementById('message').textContent === '' && document.getElementById('screen').width > 1000");
  await viewer.evaluate(`void (seen = new Set(), look = () => { const player = document.getElementById("player");
    if (player.inert) seen.add((document.getElementById("dashboard").hidden ? "nothing" : "dashboard") + ", " + document.getElementById("start-text").textContent);
    else if (!document.getElementById("message").textContent) return seen.add("picture");
    requestAnimationFrame(look); }, document.getElementById("start").click(), look())`, true);
  await shoot("connecting", 60);
  await until("the stream starts", 8000, isStreaming);
  check("the dashboard stays until there is a picture", await viewer.evaluate("[...seen]"), ["dashboard, Connecting…", "picture"]);
  // Firefox allows it only in a window with the focus, which it does not have without a screen.
  if (!process.env.FIREFOX_PORT) await until("in full screen", 1000, () => viewer.evaluate("!!document.fullscreenElement"));
  await until("the computer's screen fits it", 4000, () => viewer.evaluate(`(() => { const s = document.getElementById("screen"), stage = document.getElementById("stage");
    return Math.abs(s.width - stage.clientWidth * devicePixelRatio) < 32 && Math.abs(s.height - stage.clientHeight * devicePixelRatio) < 32; })()`));
  await shoot("stream");
  check("the address says so", await viewer.evaluate("location.hash"), "#stream");
  await click("#stop");
  await until("stopping leads back to the dashboard", 5000, async () => /Start streaming/.test(await text()));
  await until("and out of full screen", 2000, () => viewer.evaluate("!document.fullscreenElement"));
  await click("#start");
  await click("#cancel");
  await until("it can be cancelled", 1000, async () => /Start streaming/.test(await text()) && (await viewer.evaluate("document.getElementById('player').hidden")));
  check("without anything in the address", await viewer.evaluate("location.href"), link);
  await click("#start");
  await until("it starts again", 8000, isStreaming);
  await viewer.evaluate("void history.back()");
  await until("the browser's back button ends it too", 5000, async () => /Start streaming/.test(await text()));
  await click("#start");
  await until("and again", 8000, isStreaming);
  await viewer.evaluate("void setTimeout(() => location.reload(), 50)");
  await wait(1000);
  await until("a reload goes on with the stream", 8000, isStreaming);

  // Another device, paired without a browser.
  const pairOther = async (name) => {
    let status;
    for (let i = 0; i < 12 && (status = await answer("POST", "code", { body: "{}" })) === 429; i++) await wait(500);
    check(`a code for ${name}`, status, 204);
    return (await (await api("POST", "devices", { body: JSON.stringify({ code: codes().at(-1).replace(" ", ""), name }) })).json()).secret;
  };
  const other = await pairOther("<b>Phone</b>");
  const { devices } = await (await api("GET", "status", { secret: other })).json();
  check("it sees who watches", devices.map((d) => [d.name, d.own, d.watching]), [["<b>Phone</b>", true, false], [guess, false, true]]);
  check("no secrets or hashes are told", Object.keys(devices[0]).sort(), ["id", "name", "own", "paired", "used", "watching"]);
  await api("DELETE", `devices/${devices[1].id}`, { secret: other });
  await until("a removed device is cut off at once", 2000, async () => /not paired any more/.test(await text()));
  await shoot("removed");
  check("and has no access", await answer("GET", "status", { secret }), 401);
  await click("#retry");
  await until("trying again asks to pair again", 5000, async () => /Pair this device/.test(await text()));
  await wait(5000);
  await click("#ask .primary");
  await until("a new code", 3000, () => codes().length === 3);
  await enter(codes()[2]);
  await until("paired again", 5000, async () => (await list()).length === 2);
  check("names are only text", await list(), [guess, "<b>Phone</b>"]);
  check("without the old problem", await viewer.evaluate("document.getElementById('stream-problem').textContent"), "");
  await shoot("home");
  await viewer.resize(390, 844, 2);
  await shoot("phone");
  await viewer.resize(1100, 800, 1);
  await click("#devices li:nth-child(2) button");
  await shoot("remove");
  await click("#devices .danger");
  await until("removing a device from the page", 3000, async () => JSON.stringify(await list()) === JSON.stringify([guess]));
  check("it has no access any more", await answer("GET", "status", { secret: other }), 401);

  host.kill("SIGKILL");
  await until("the page tells when skylight is gone", 9000, async () => /does not answer/.test(await text()));
  await serve();
  await until("still paired after a new start", 9000, async () => /Ready/.test(await text()));

  const isLocked = () => execFileSync("hyprctl", ["locked"]).toString().trim() === "true";
  if (!isLocked()) execFileSync("loginctl", ["lock-session"], { env: { ...process.env, LOCKER } }); // skylight may have done it
  await until("locked", 5000, isLocked);
  check("no codes while the computer is locked", [await answer("POST", "code", { body: "{}" }), codes()], [409, []]);
  execFileSync("qs", ["-p", lock, "ipc", "call", "lock", "unlock"], { timeout: 5000 });
  await wait(300);
  await api("POST", "code", { body: "{}" });
  const guesses = [];
  for (let i = 0; i < 11; i++) guesses.push(await answer("POST", "devices", { body: JSON.stringify({ code: "12345", name: "x" }) }));
  check("the right code does not help after ten wrong ones", [new Set(guesses).size, await answer("POST", "devices", { body: JSON.stringify({ code: codes()[0].replace(" ", ""), name: "x" }) })], [1, 403]);
} catch (error) {
  failed++;
  console.log("FAILED", error.stack);
} finally {
  await viewer?.close();
  host?.kill("SIGKILL");
}
console.log(failed ? `${failed} failed\n${host?.said}` : "all passed");
process.exit(failed ? 1 : 0);
