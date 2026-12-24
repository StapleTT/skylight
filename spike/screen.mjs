#!/usr/bin/env node
// The virtual screen: whether it follows the viewer's window, whether the others come back whatever happens, and whether the
// viewer comes back after a lost connection. In a second Hyprland, whose two screens stand for the real ones.
// usage: hidden.sh screen.mjs follow    # sizes and cursors
//        hidden.sh screen.mjs restore   # leaving and crashes
//        hidden.sh screen.mjs drop      # short interruptions, another browser, a new start of skylight
//        hidden.sh screen.mjs away      # a viewer that sleeps for longer
//        ADDRESS=192.168.1.10 hidden.sh firefox.sh me@laptop screen.mjs follow    # or drop
import { spawn, execFileSync } from "node:child_process";
import dgram from "node:dgram";
import net from "node:net";
import { appendFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, wait } from "./drive.mjs";

const folder = process.env.XDG_RUNTIME_DIR;
if (!folder.startsWith("/tmp/sky-")) throw new Error("run this with hidden.sh, or it turns your screens off");
const skylight = join(dirname(fileURLToPath(import.meta.url)), "../target/release/skylight");
const part = process.argv[2];
const port = { follow: 48124, restore: 48126, drop: 48128, away: 48130 }[part];
if (!port) throw new Error("which part? follow, restore, drop or away");
const address = process.env.ADDRESS ?? "127.0.0.1";
const running = [];
const hyprctl = (...args) => execFileSync("hyprctl", args, { timeout: 5000 }).toString();
const json = (...args) => JSON.parse(hyprctl("-j", ...args));
let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? "ok    " : "FAILED"} ${what}${ok ? "" : `\n         got  ${JSON.stringify(got)}\n         want ${JSON.stringify(want)}`}`);
};
// Wait for something to become true, and tell how long it took.
const until = async (what, limit, done) => {
  const start = performance.now();
  while (performance.now() < start + limit) {
    if (await done()) return console.log(`ok     ${what} (${((performance.now() - start) / 1000).toFixed(1)} s)`), true;
    await wait(50);
  }
  failed++;
  console.log(`FAILED ${what} within ${limit / 1000} s: ${layout()}; app on workspace ${windows()}; shown ${json("activeworkspace").id}`);
};

const layout = () => json("monitors", "all").filter((m) => !m.disabled).map((m) => `${m.name} ${m.width}x${m.height} ${m.scale}`).sort().join(", ");
const windows = () => json("clients").map((c) => c.workspace.id + " on " + json("monitors", "all").find((m) => m.id === c.monitor)?.name).join(", ");

const isLocked = () => hyprctl("locked").trim() === "true";
const lockFile = join(dirname(fileURLToPath(import.meta.url)), "lock.qml");
const LOCKER = `qs -p ${lockFile}`;

async function serve(environment = { LOCKER }) {
  const host = spawn(skylight, ["serve", "virtual", `${part === "drop" || part === "away" ? "127.0.0.1" : address}:${port}`], { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, ...environment } });
  running.push(host);
  host.said = "";
  for (const out of [host.stdout, host.stderr]) out.on("data", (d) => (host.said += d));
  for (let i = 0; i < 100 && !/open \S+/.test(host.said); i++) await wait(50);
  host.link = host.said.match(/open (\S+)/)?.[1];
  if (!host.link) throw new Error("skylight printed no link: " + host.said);
  return host;
}

// Stands for the network between viewer and host. While it is cut, nothing arrives and nobody is told.
function relay(from, to) {
  let isCut = false;
  const sockets = new Set();
  const flow = (socket) => (isCut ? socket.pause() : socket.resume());
  net.createServer((near) => {
    const far = net.connect(to, "127.0.0.1");
    for (const [one, other] of [[near, far], [far, near]]) {
      sockets.add(one);
      one.on("data", (d) => other.write(d)).on("close", () => (sockets.delete(one), other.destroy())).on("error", () => {});
      flow(one);
    }
  }).listen(from, address);
  const near = dgram.createSocket("udp4");
  const ways = new Map();
  near.on("message", (packet, { port, address }) => {
    if (isCut) return;
    let far = ways.get(port);
    if (!far) {
      ways.set(port, (far = dgram.createSocket("udp4")));
      far.on("message", (answer) => isCut || near.send(answer, port, address)).on("error", () => {});
    }
    far.send(packet, to, "127.0.0.1");
  }).bind(from, address);
  return (cut) => { isCut = cut; sockets.forEach(flow); };
}

// Stops or continues a program with everything it started, which is what sleep does to it.
function signalAll(pid, signal) {
  const all = execFileSync("ps", ["-eo", "pid=,ppid="]).toString().trim().split("\n").map((l) => l.trim().split(/\s+/).map(Number));
  const tree = [pid];
  for (const parent of tree) tree.push(...all.filter(([, p]) => p === parent).map(([child]) => child));
  for (const p of tree) process.kill(p, signal);
}

let viewer, second;
try {
  hyprctl("output", "create", "headless", "REAL2");
  await wait(300);
  const page = `<title>app</title><body style="margin:0;background:#fff" onkeydown="document.title += event.key">` +
    ["default", "pointer", "text", "ew-resize"].map((c, i) => `<div style="cursor:${c};position:absolute;top:0;bottom:0;left:${i * 25}%;width:25%"></div>`).join("");
  writeFileSync(join(folder, "app.html"), page);
  running.push(spawn("brave", ["--ozone-platform=wayland", "--start-fullscreen", "--no-first-run", "--simulate-outdated-no-au=Tue, 31 Dec 2099 23:59:59 GMT", `--user-data-dir=${folder}/app`, "file://" + join(folder, "app.html")], { stdio: "ignore" }));
  await until("the app has started", 10000, () => json("clients").length === 1);
  const before = [layout(), windows()];
  console.log("      ", before.join("; app on workspace "));

  let host = await serve();
  check("nothing changes before somebody watches", [layout(), windows()], before);
  viewer = await startBrowser();
  const open = async (link) => { await viewer.open("about:blank"); await viewer.open(link); };
  const size = () => viewer.evaluate(`(() => { const s = document.getElementById("screen"), b = s.getBoundingClientRect(), k = devicePixelRatio;
    return s.width + "x" + s.height + (Math.abs(b.width * k - s.width) < 0.1 && Math.abs(b.height * k - s.height) < 0.1 ? "" : " stretched to " + b.width * k + "x" + b.height * k); })()`);
  await viewer.resize(1280, 800, 1.25);
  let link = host.link, cut;
  if (part === "drop" || part === "away") {
    cut = relay(port + 1, port);
    link = link.replace(/\/\/[^/]+/, `//${address}:${port + 1}`);
  }
  await open(link);
  await until("a picture as large as the window", 8000, async () => (await size()) === "1600x1000");
  check("only the virtual screen is on", layout(), "SKYLIGHT 1600x1000 1.25");
  check("the app moved there", windows(), "1 on SKYLIGHT");
  await until("the app is shown", 3000, () => json("activeworkspace").id === 1);

  const memory = () => execFileSync("nvidia-smi", ["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).toString()
    .split("\n").map((l) => l.split(", ").map(Number)).filter((l) => l[0] === host.pid).reduce((sum, l) => sum + l[1], 0);

  if (part === "follow") {
    await viewer.evaluate(`void (point = (x, y) => { const s = document.getElementById("screen").getBoundingClientRect();
      document.getElementById("stage").dispatchEvent(new PointerEvent("pointermove", { clientX: s.x + s.width * x, clientY: s.y + s.height * y })); })`);
    await viewer.evaluate(`void (corner = null, skylight.onFrame = (picture) => { const c = new OffscreenCanvas(80, 80).getContext("2d");
      c.drawImage(picture, picture.displayWidth * 0.625 - 40, picture.displayHeight / 2 - 40, 80, 80, 0, 0, 80, 80); picture.close();
      corner = Math.min(...c.getImageData(0, 0, 80, 80).data); })`);
    const looks = [];
    for (const x of [0.125, 0.375, 0.625, 0.875, 0.125, 0.625]) {
      await viewer.evaluate(`point(${x}, 0.5)`);
      await wait(500);
      looks.push(await viewer.evaluate("document.getElementById('stage').style.cursor"));
    }
    check("the browser draws the cursors", looks.map((l) => /^image-set\(url\("data:image\/png.*1\.25/.test(l)), looks.map(() => true));
    check("each has its own look", [new Set(looks).size, looks[4] === looks[0], looks[5] === looks[2]], [4, true, true]);
    if (failed) console.log(looks.map((l) => l.slice(0, 60) + " … " + l.slice(-40)).join("\n"));
    check("the picture has none", (await viewer.evaluate("corner")) > 230, true);

    const used = [memory()];
    for (const [w, h, scale, want] of [[1000, 700, 1, "1000x700"], [1707, 960, 1.5, "2556x1440"], [501, 703, 1, "500x702"], [1470, 923, 2, "2940x1846"], [1280, 800, 1.25, "1600x1000"]]) {
      await viewer.resize(w, h, scale);
      await until(`a window of ${w}x${h} at ${scale} gets ${want}`, 6000, async () => (await size()) === want);
      check("and the screen too", layout(), `SKYLIGHT ${want} ${scale}`);
    }
    used.push(memory());
    console.log(`       graphics memory: ${used.join(" MB, after five sizes ")} MB`);
    check("no memory was lost", used[1] - used[0] < 40, true);

    appendFileSync(join(folder, "hyprland.lua"), "-- edited\n");
    hyprctl("reload");
    await wait(200);
    await until("back after the configuration was reloaded", 6000, async () => layout() === "SKYLIGHT 1600x1000 1.25" && (await size()) === "1600x1000");
  } else if (part === "drop" || part === "away") {
    const says = () => viewer.evaluate("document.getElementById('message').textContent");
    const visits = () => host.said.split(": watching").length - 1;
    const typed = () => json("clients")[0].title.match(/^app(\w*)/)?.[1];
    const type = (key) => viewer.evaluate(`void ["keydown", "keyup"].forEach((type) => document.getElementById("stage").dispatchEvent(
      new KeyboardEvent(type, { code: "Key${key.toUpperCase()}", key: "${key}", bubbles: true, cancelable: true })))`);
    const returned = async (count) => visits() === count && (await says()) === "";
    await type("a");
    await until("keys arrive", 2000, () => typed() === "a");

    if (part === "drop") {
      let changed = false;
      const watch = setInterval(() => { if (layout() !== "SKYLIGHT 1600x1000 1.25" || isLocked()) changed = true; }, 100);
      cut(true);
      await until("the page tells that something is wrong", 4000, async () => (await says()) === "The host does not answer…");
      cut(false);
      await until("it goes on after a short interruption", 3000, () => returned(1));
      await type("b");
      await until("keys arrive once", 2000, () => typed() === "ab");

      cut(true);
      await until("the page gives the connection up", 9000, async () => /Connecting again/.test(await says()));
      await wait(3000);
      cut(false);
      await until("it comes back after a longer interruption", 8000, () => returned(2));
      await type("c");
      await wait(500);
      check("keys still arrive once", typed(), "abc");
      check("the screen stayed and nothing was locked", changed, false);
      clearInterval(watch);

      if (!process.env.FIREFOX_PORT) {
        cut(true);
        second = await startBrowser();
        await second.resize(1280, 800, 1.25);
        await second.open(host.link);
        await until("another browser takes over", 8000, () => visits() === 3);
        await until("the first gives up", 9000, async () => /Connecting again/.test(await says()));
        cut(false);
        await until("and is not let in again", 9000, async () => /another browser. Reload/.test(await says()));
        check("the other one still watches", [visits(), await second.evaluate("document.getElementById('message').textContent")], [3, ""]);
        await second.close();
        second = null;
        await viewer.open("about:blank");
        await viewer.open(link);
        await until("opening it again works", 8000, () => returned(4));
      }
      host.kill("SIGKILL");
      await until("the page notices that skylight is gone", 9000, async () => /Connecting again/.test(await says()));
      await until("the screens are back", 9000, () => layout() === before[0]);
      host = await serve();
      await until("the old link does not work for a new start", 9000, async () => /no longer valid.*Reload/.test(await says()));
    } else {
      const unlock = () => execFileSync("qs", ["-p", lockFile, "ipc", "call", "lock", "unlock"], { timeout: 5000 });
      const isBack = () => layout() === before[0] && isLocked();
      signalAll(viewer.pid, "SIGSTOP");
      await until("the computer is locked while the viewer sleeps", 26000, isBack);
      signalAll(viewer.pid, "SIGCONT");
      await until("the viewer comes back when it wakes up", 12000, () => returned(2));
      check("on the virtual screen, still locked", [layout(), isLocked()], ["SKYLIGHT 1600x1000 1.25", true]);
      unlock();
      await until("unlocked", 3000, () => !isLocked());
      await type("b");
      await until("keys arrive once", 2000, () => typed() === "ab");

      cut(true);
      await until("locked again after the connection was lost", 26000, isBack);
      await wait(500);
      unlock();
      await until("somebody unlocks the computer itself", 3000, () => !isLocked());
      cut(false);
      await until("the viewer does not disturb them", 9000, async () => /somebody is using the computer now. Reload/.test(await says()));
      check("the screens stay on", [layout(), isLocked()], [before[0], false]);
      await viewer.open("about:blank");
      await viewer.open(link);
      await until("opening it again takes over", 8000, () => returned(3));
    }
  } else {
    // The real screens must not come on before the computer is locked.
    let seen = false;
    const watch = setInterval(() => { if (layout() !== "SKYLIGHT 1600x1000 1.25" && !isLocked()) seen = true; }, 40);
    const isBack = () => layout() === before[0] && windows() === before[1] && isLocked() && json("activeworkspace").id === 1;
    const unlock = async () => {
      clearInterval(watch);
      execFileSync("qs", ["-p", lockFile, "ipc", "call", "lock", "unlock"], { timeout: 5000 });
      await until("unlocking works", 3000, () => !isLocked());
    };
    const lock = async () => {
      execFileSync("loginctl", ["lock-session"], { timeout: 5000, env: { ...process.env, LOCKER } });
      await until("locked by hand", 3000, () => isLocked() && json("activeworkspace").id > 1000);
      await wait(300);
    };
    const connect = async (what) => {
      await open(host.link);
      await until(what, 8000, async () => (await size()) === "1600x1000" && layout().startsWith("SKYLIGHT"));
      await wait(1000);
    };

    await viewer.open("about:blank");
    await wait(2000);
    check("it stays for a moment", [layout(), isLocked()], ["SKYLIGHT 1600x1000 1.25", false]);
    await until("then everything is as before, but locked", 15000, isBack);
    check("nobody could see anything in between", seen, false);
    check("nothing is held on the GPU any more", memory() < 50, true);

    await connect("a picture while it is locked");
    check("connecting does not unlock it", isLocked(), true);
    await unlock();
    check("the app is shown after unlocking", json("activeworkspace").id, 1);

    host.kill("SIGKILL");
    await until("everything is as before after a crash", 6000, isBack);
    await unlock();
    check("and the app is shown", json("activeworkspace").id, 1);

    await lock();
    host = await serve({ LOCKER: "" });
    await connect("a picture after it was locked by hand");
    await unlock();
    check("the app is shown then too", json("activeworkspace").id, 1);

    await lock();
    hyprctl("eval", 'hl.dispatch(hl.dsp.dpms({ action = "off" }))');
    host.kill("SIGINT");
    await until("everything is as before after Ctrl+C", 6000, isBack);
    await until("the screens sleep on", 2000, () => json("monitors").every((m) => !m.dpmsStatus));
    hyprctl("eval", 'hl.dispatch(hl.dsp.dpms({ action = "on" }))');
    await unlock();

    host = await serve({ LOCKER: "" });
    await connect("a picture again");
    host.kill("SIGTERM");
    await until("locked even if nothing listens to loginctl", 8000, isBack);
    check("nothing went wrong on the host", /rror|panick|cannot|could not be/.test(host.said) && host.said.replace(/open \S+/, ""), false);
  }
} catch (error) {
  failed++;
  console.log("FAILED", error.stack);
} finally {
  if (viewer?.pid) signalAll(viewer.pid, "SIGCONT");
  await viewer?.close();
  await second?.close();
  for (const p of running) p.kill("SIGKILL");
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
