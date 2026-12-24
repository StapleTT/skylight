#!/usr/bin/env node
// Use the page like a person would, with mouse and keyboard, and check what an app on the host gets. The app is a browser
// too, in a second Hyprland, so nothing here reaches the real desktop.
// usage: hidden.sh input.mjs
//        ADDRESS=192.168.1.10 hidden.sh firefox.sh me@laptop input.mjs
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { PAIRED } from "./drive.mjs";

if (!process.env.XDG_RUNTIME_DIR.startsWith("/tmp/sky-")) throw new Error("run this with hidden.sh, or it types into your desktop");
const wait = (ms) => new Promise((r) => setTimeout(r, ms));
const skylight = join(dirname(fileURLToPath(import.meta.url)), "../target/release/skylight");
const running = [];
const profile = mkdtempSync(join(process.env.XDG_RUNTIME_DIR, "b-"));

async function brave(name, flags, url) {
  const browser = spawn("brave", ["--remote-debugging-port=0", `--user-data-dir=${join(profile, name)}`, "--no-first-run",
    "--ignore-certificate-errors", "--simulate-outdated-no-au=Tue, 31 Dec 2099 23:59:59 GMT", ...flags, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  running.push(browser);
  const port = await new Promise((resolve, reject) => {
    let text = "";
    browser.stderr.on("data", (d) => { text += d; const m = text.match(/ws:\/\/[^:]+:(\d+)/); if (m) resolve(m[1]); });
    setTimeout(() => reject(new Error(name + " did not start: " + text.slice(-400))), 10000);
  });
  const tab = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page");
  const socket = new WebSocket(tab.webSocketDebuggerUrl);
  await new Promise((r) => (socket.onopen = r));
  let id = 0;
  const calls = new Map();
  socket.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) calls.get(m.id)(m);
    else if (m.method === "Runtime.exceptionThrown") console.log(name, "exception:", m.params.exceptionDetails.exception?.description);
  };
  const call = (method, params = {}) => new Promise((r, no) => {
    calls.set(++id, r);
    socket.send(JSON.stringify({ id, method, params }));
    setTimeout(() => no(new Error(`${name} does not answer ${method} ${JSON.stringify(params).slice(0, 80)}`)), 5000).unref();
  });
  const evaluate = async (expression) => {
    const { result } = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description);
    return result.result.value;
  };
  await call("Runtime.enable");
  await call("Page.enable");
  await call("Page.addScriptToEvaluateOnNewDocument", { source: PAIRED });
  await call("Page.navigate", { url });
  const allow = () => call("Browser.grantPermissions", { permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"] });
  return {
    call, evaluate, browser,
    clipboard: async () => { await allow(); return evaluate("navigator.clipboard.readText()"); },
    setClipboard: async (text) => { await allow(); await evaluate(`navigator.clipboard.writeText(${JSON.stringify(text)})`); },
    paste: async () => { for (const type of ["rawKeyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, code: "KeyV", key: "v", modifiers: 2, windowsVirtualKeyCode: 86, commands: type === "keyUp" ? [] : ["paste"] }); },
  };
}

// The Firefox of firefox.sh, made to look like the one above as far as this test needs it.
async function firefox(port, url) {
  const socket = new WebSocket(`ws://127.0.0.1:${port}/session`);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = () => reject(new Error("no Firefox")); });
  let id = 0;
  const calls = new Map();
  socket.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) calls.get(m.id)(m);
    else if (m.params?.level === "error") console.log("viewer says:", m.params.text);
  };
  const send = (method, params) => new Promise((resolve, reject) => {
    calls.set(++id, (m) => (m.error ? reject(new Error(method + ": " + m.message)) : resolve(m.result)));
    socket.send(JSON.stringify({ id, method, params }));
  });
  await send("session.new", { capabilities: { alwaysMatch: { acceptInsecureCerts: true } } });
  await send("session.subscribe", { events: ["log.entryAdded"] });
  const { context } = (await send("browsingContext.getTree", {})).contexts[0];
  await send("script.addPreloadScript", { functionDeclaration: `() => { ${PAIRED} }` });
  await send("browsingContext.navigate", { context, url, wait: "complete" });
  const special = { ShiftLeft: "\uE008", ControlLeft: "\uE009", AltLeft: "\uE00A", AltRight: "\uE052", ArrowLeft: "\uE012", Enter: "\uE006", Tab: "\uE004",
    F5: "\uE035", Delete: "\uE017", Escape: "\uE00C", NumpadAdd: "\uE025" };
  const act = (source, action) => send("input.performActions", { context, actions: [{ ...source, actions: [action] }] });
  const call = async (method, p) => {
    if (method === "Page.navigate") return send("browsingContext.navigate", { context, url: p.url });
    if (method === "Input.dispatchKeyEvent") return act({ type: "key", id: "k" }, { type: p.type === "keyUp" ? "keyUp" : "keyDown", value: special[p.code] ?? p.key });
    const [x, y] = [Math.round(p.x), Math.round(p.y)];
    if (p.type === "mouseWheel") return act({ type: "wheel", id: "w" }, { type: "scroll", x, y, deltaX: p.deltaX, deltaY: p.deltaY });
    const mouse = { type: "pointer", id: "m", parameters: { pointerType: "mouse" } };
    if (p.type === "mouseMoved") return act(mouse, { type: "pointerMove", x, y });
    return act(mouse, { type: p.type === "mousePressed" ? "pointerDown" : "pointerUp", button: { left: 0, middle: 1, right: 2 }[p.button] });
  };
  const evaluate = async (expression) => {
    const answer = await send("script.evaluate", { expression: `(async () => JSON.stringify(await (${expression})))()`, target: { context }, awaitPromise: true });
    if (answer.exceptionDetails) throw new Error(answer.exceptionDetails.text);
    return answer.result.value && JSON.parse(answer.result.value);
  };
  await evaluate("void (document.hasFocus = () => true)"); // without a window it says that it has none
  return {
    call, evaluate,
    // Firefox lets a page write only after a key press, and hands it out only with a paste.
    setClipboard: async (text) => {
      await evaluate("void document.getElementById('stage').blur()");
      for (const type of ["rawKeyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, code: "KeyM", key: "m" });
      await evaluate(`navigator.clipboard.writeText(${JSON.stringify(text)})`);
    },
    paste: async () => { for (const type of ["rawKeyDown", "keyUp"]) await call("Input.dispatchKeyEvent", { type, code: "KeyV", key: "v" }); },
  };
}

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? "ok    " : "FAILED"} ${what}${ok ? "" : `\n         got  ${JSON.stringify(got)}\n         want ${JSON.stringify(want)}`}`);
};

try {
  const output = "SKYIN";
  execFileSync("hyprctl", ["output", "create", "headless", output]);
  await wait(300);
  execFileSync("hyprctl", ["eval", `hl.window_rule({ name = "app", match = { class = "brave.*" }, monitor = "${output}", fullscreen = true })`]);
  writeFileSync(join(profile, "app.html"), `<body style="margin:0;height:3000px"><script>
    log = [];
    const mods = (e) => (e.ctrlKey ? "C" : "") + (e.altKey ? "A" : "") + (e.shiftKey ? "S" : "") + (e.metaKey ? "M" : "");
    for (const t of ["keydown", "keyup"]) addEventListener(t, (e) => { if (!e.ctrlKey || e.code !== "KeyV") e.preventDefault(); if (!e.repeat) log.push([t, e.code, e.key, mods(e)]); else repeats++; });
    for (const t of ["mousedown", "mouseup"]) addEventListener(t, (e) => { e.preventDefault(); log.push([t, e.button, mods(e)]); });
    addEventListener("mousemove", (e) => at = [e.clientX, e.clientY + outerHeight - innerHeight]);
    addEventListener("keydown", (e) => { if (e.code === "KeyZ" && !e.repeat) document.body.style.background = (dark = !dark) ? "#000" : "#fff"; });
    dark = false;
    addEventListener("paste", (e) => log.push(["paste", e.clipboardData.getData("text")]));
    addEventListener("contextmenu", (e) => e.preventDefault());
    addEventListener("wheel", (e) => { e.preventDefault(); wheel = [wheel[0] + e.deltaX, wheel[1] + e.deltaY]; }, { passive: false });
    at = null; wheel = [0, 0]; repeats = 0;
  </script>`);
  const app = await brave("app", ["--ozone-platform=wayland", "--start-fullscreen"], "file://" + join(profile, "app.html"));
  const host = spawn(skylight, ["serve", output, `${process.env.ADDRESS ?? "127.0.0.1"}:48122`], { stdio: ["ignore", "pipe", "pipe"] });
  running.push(host);
  let said = "";
  const link = await new Promise((resolve, reject) => {
    for (const out of [host.stdout, host.stderr]) out.on("data", (d) => (said += d));
    setTimeout(() => reject(new Error("skylight printed no link: " + said)), 8000).unref();
    host.once("exit", () => reject(new Error("skylight ended: " + said)));
    const look = setInterval(() => { const m = said.match(/open (\S+)/); if (m) { clearInterval(look); resolve(m[1] + "#stream"); } }, 50);
  });
  const viewer = process.env.FIREFOX_PORT ? await firefox(process.env.FIREFOX_PORT, link) : await brave("viewer", ["--headless=new", "--window-size=1000,800"], link);
  await wait(2500);
  const take = async () => { await wait(250); return app.evaluate("(() => { const l = log; log = []; return l; })()"); };
  const key = (type, code, key, more = {}) => viewer.call("Input.dispatchKeyEvent", { type, code, key, ...more });
  const tap = async (code, k) => { await key("rawKeyDown", code, k); await key("keyUp", code, k); };
  const mouse = (type, x, y, more = {}) => viewer.call("Input.dispatchMouseEvent", { type, x, y, ...more });

  // Where the picture is within the viewer's window, which has another shape.
  const box = await viewer.evaluate(`(() => { const s = document.getElementById("screen"), b = s.getBoundingClientRect(); const k = Math.min(b.width / s.width, b.height / s.height);
    return { x: b.x + (b.width - s.width * k) / 2, y: b.y + (b.height - s.height * k) / 2, k, w: s.width, h: s.height }; })()`);
  console.log(`screen ${box.w}x${box.h}, shown at ${box.k.toFixed(3)} of its size`);
  const on = (x, y) => [box.x + x * box.k, box.y + y * box.k];

  await mouse("mouseMoved", ...on(640, 360));
  await wait(300);
  const origin = await app.evaluate("[screen.width, screen.height, innerWidth, innerHeight]");
  console.log("app sees screen and window", origin.join(" "));
  if (origin[2] !== box.w && origin[3] !== box.h) console.log(execFileSync("hyprctl", ["clients"]).toString().split("\n").filter((l) => /title|class|monitor|size|fullscreen:/.test(l)).join("\n"));
  const off = [];
  for (const [x, y] of [[100, 100], [640, 360], [1200, 650], [333, 555]]) {
    await mouse("mouseMoved", ...on(x, y));
    await wait(120);
    const at = await app.evaluate("at");
    off.push(at ? Math.max(Math.abs(at[0] - x), Math.abs(at[1] - y)) : null);
  }
  check("pointer lands within 1.5 pixels", off.every((o) => o !== null && o <= 1.5) || off, true);
  await mouse("mouseMoved", ...on(640, 360));
  await mouse("mousePressed", ...on(640, 360), { button: "left", buttons: 1, clickCount: 1 });
  await mouse("mouseReleased", ...on(640, 360), { button: "left", clickCount: 1 });
  await mouse("mousePressed", ...on(640, 360), { button: "right", buttons: 2, clickCount: 1 });
  await mouse("mouseReleased", ...on(640, 360), { button: "right", clickCount: 1 });
  await mouse("mousePressed", ...on(640, 360), { button: "middle", buttons: 4, clickCount: 1 });
  await mouse("mouseReleased", ...on(640, 360), { button: "middle", clickCount: 1 });
  check("left, right and middle click", await take(), [["mousedown", 0, ""], ["mouseup", 0, ""], ["mousedown", 2, ""], ["mouseup", 2, ""], ["mousedown", 1, ""], ["mouseup", 1, ""]]);
  await mouse("mouseWheel", ...on(640, 360), { deltaX: 0, deltaY: 200 });
  await wait(400);
  const down = await app.evaluate("(() => { const w = wheel; wheel = [0, 0]; return w; })()");
  await mouse("mouseWheel", ...on(640, 360), { deltaX: 0, deltaY: -30 });
  await wait(400);
  const up = await app.evaluate("(() => { const w = wheel; wheel = [0, 0]; return w; })()");
  console.log("       scrolled by", JSON.stringify(down), "and", JSON.stringify(up));
  check("wheel scrolls down, then a little up", [Math.sign(down[1]), Math.sign(up[1]), down[0]], [1, -1, 0]);

  await tap("KeyA", "a");
  check("a letter", await take(), [["keydown", "KeyA", "a", ""], ["keyup", "KeyA", "a", ""]]);
  await key("rawKeyDown", "ShiftLeft", "Shift"); await tap("KeyA", "A"); await tap("Digit1", "!"); await key("keyUp", "ShiftLeft", "Shift");
  check("shift", (await take()).map((l) => l.slice(0, 3).join(" ")), ["keydown ShiftLeft Shift", "keydown KeyA A", "keyup KeyA A", "keydown Digit1 !", "keyup Digit1 !", "keyup ShiftLeft Shift"]);
  await key("rawKeyDown", "ControlLeft", "Control"); await key("rawKeyDown", "AltLeft", "Alt"); await tap("KeyC", "c"); await key("keyUp", "AltLeft", "Alt"); await key("keyUp", "ControlLeft", "Control");
  check("control and alt", (await take()).find((l) => l[1] === "KeyC"), ["keydown", "KeyC", "c", "CA"]);
  await key("rawKeyDown", "AltRight", "Alt"); await tap("KeyX", "x"); await key("keyUp", "AltRight", "Alt");
  check("right alt is super", (await take()).map((l) => l[1] + l[3]).filter((l) => l.startsWith("KeyX")), ["KeyXM", "KeyXM"]);
  const bound = join(process.env.XDG_RUNTIME_DIR, "bound");
  execFileSync("hyprctl", ["eval", `hl.bind("SUPER + B", hl.dsp.exec_cmd("touch ${bound}"))`]);
  await key("rawKeyDown", "AltRight", "Alt"); await tap("KeyB", "b"); await key("keyUp", "AltRight", "Alt"); await take(); await wait(300);
  check("a shortcut of Hyprland", existsSync(bound), true);
  for (const [code, k] of [["ArrowLeft", "ArrowLeft"], ["Enter", "Enter"], ["Tab", "Tab"], ["F5", "F5"], ["Delete", "Delete"], ["Slash", "/"], ["NumpadAdd", "+"], ["Escape", "Escape"]]) await tap(code, k);
  check("other keys", (await take()).filter((l) => l[0] === "keydown").map((l) => l[1]), ["ArrowLeft", "Enter", "Tab", "F5", "Delete", "Slash", "NumpadAdd", "Escape"]);

  // On virtual screens like this one, Hyprland draws the cursor into the picture, so the browser must not show another one.
  // For the real thing see watch_the_real_cursor in cursor.rs.
  check("no second cursor", await viewer.evaluate("document.getElementById('stage').style.cursor"), "none");

  const host_ = (command, input = "") => execFileSync("bash", ["-c", command], { input, timeout: 3000, stdio: ["pipe", "pipe", "ignore"] }).toString();
  const known = async () => { await wait(400); return viewer.evaluate("skylight.clipboard.known"); };
  const paste = async () => { await key("rawKeyDown", "ControlLeft", "Control"); await viewer.paste(); await key("keyUp", "ControlLeft", "Control"); await wait(300); return (await take()).filter((l) => l[0] === "paste").map((l) => l[1]); };
  // What another program of the viewer's computer does while the page is in the background.
  const copyHere = async (text) => { await viewer.setClipboard(text); await viewer.evaluate("dispatchEvent(new Event('blur')), dispatchEvent(new Event('focus')), document.getElementById('stage').focus()"); };
  const text = 'from the host\n\tC:\\new "ü" 🦊\n';
  await tap("KeyM", "m"); host_("wl-copy --type text/plain", text);
  check("text copied on the host arrives", await known(), text);
  if (viewer.clipboard) check("it is in the browser's clipboard", await viewer.clipboard(), text);
  await take();
  check("and pasting it there works", await paste(), [text]);
  const here = 'from the viewer\n\\n ß 🐟';
  await copyHere(here);
  check("text copied here is pasted there", await paste(), [here]);
  check("and stays in the host's clipboard", host_("wl-paste --no-newline"), here);
  const long = "0123456789äöü\n".repeat(20000);
  await copyHere(long);
  check("a long text", (await paste()).map((t) => t === long), [true]);
  host_("wl-copy --type image/png", "not really"); await wait(300); await paste();
  check("a picture copied there survives a paste", host_("wl-paste --list-types").trim(), "image/png");
  host_("wl-copy --sensitive", "secret"); await wait(300);
  check("a password stays there", (await known()) === "secret", false);

  // From the key event in the page until a picture that shows what the app did with it is decoded.
  await viewer.evaluate(`(() => { took = []; let pressed = 0, was = null;
    addEventListener("keydown", (e) => { if (e.code === "KeyZ") pressed = performance.now(); }, true);
    const small = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
    skylight.onFrame = (picture) => { small.drawImage(picture, 640, 600, 1, 1, 0, 0, 1, 1); picture.close();
      const bright = small.getImageData(0, 0, 1, 1).data[0] > 128;
      if (was !== null && bright !== was && pressed) { took.push(performance.now() - pressed); pressed = 0; } was = bright; }; })()`);
  await tap("KeyM", "m");
  for (let i = 0; i < 16; i++) { await tap("KeyZ", "z"); await wait(170 + 7 * i); }
  const took = (await viewer.evaluate("(() => { skylight.onFrame = null; return took; })()")).sort((a, b) => a - b);
  console.log(`       key to picture: ${took.length} measured, median ${took[took.length >> 1]?.toFixed(0)} ms, slowest ${took.at(-1)?.toFixed(0)} ms`);
  await take();

  await key("rawKeyDown", "KeyJ", "j"); await wait(1600);
  check("a held key stays held and repeats", [(await take()).length, (await app.evaluate("repeats")) > 10], [1, true]);
  await viewer.evaluate("dispatchEvent(new Event('blur'))");
  check("released when the page loses the focus", (await take()).map((l) => l[0] + l[1]), ["keyupKeyJ"]);
  await key("keyUp", "KeyJ", "j");
  await key("rawKeyDown", "KeyK", "k"); await key("rawKeyDown", "ControlLeft", "Control"); await take();
  if (viewer.browser) {
  viewer.browser.kill("SIGSTOP"); // a connection that just goes silent
  for (const pid of execFileSync("pgrep", ["-f", join(profile, "viewer")]).toString().split("\n").filter(Boolean)) try { process.kill(Number(pid), "SIGSTOP"); } catch {}
  await wait(1300);
  check("released when the browser goes silent", (await take()).map((l) => l[0] + l[1]).sort(), ["keyupControlLeft", "keyupKeyK"]);
  for (const pid of execFileSync("pgrep", ["-f", join(profile, "viewer")]).toString().split("\n").filter(Boolean)) try { process.kill(Number(pid), "SIGCONT"); } catch {}
  }
  await wait(500); await key("keyUp", "KeyK", "k"); await key("keyUp", "ControlLeft", "Control"); await take();
  await key("rawKeyDown", "KeyL", "l"); await take();
  await viewer.call("Page.navigate", { url: "about:blank" });
  check("released when the page is closed", (await take()).map((l) => l[0] + l[1]), ["keyupKeyL"]);
  if (/rror|panick/.test(said)) { failed++; console.log("host said:", said.replace(/open \S+/, "")); }
  if (process.argv[2]) await wait(Number(process.argv[2]) * 1000);
} catch (error) {
  failed++;
  console.log("FAILED", error.stack);
} finally {
  for (const p of running) p.kill("SIGKILL");
  await wait(300);
  rmSync(profile, { recursive: true, force: true }); // made above by mkdtemp
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
