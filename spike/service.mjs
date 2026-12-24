#!/usr/bin/env node
// Runs skylight-host.service under the real systemd, but for the desktop of hidden.sh, and checks that the computer is locked
// and its screens are back however it ends.
// usage: hidden.sh service.mjs
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, wait } from "./drive.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const folder = process.env.XDG_RUNTIME_DIR;
if (!folder.startsWith("/tmp/sky-")) throw new Error("run this with hidden.sh, or it turns your screens off");
const port = Number(process.env.PORT ?? 48134);
const name = `skylight-test-${port}`;
const manager = `/run/user/${process.getuid()}`;
const units = join(manager, "systemd/user");
const lock = join(here, "lock.qml");
const run = (command, ...args) => execFileSync(command, args, { timeout: 15000 }).toString().trim();
const systemctl = (...args) =>
  execFileSync("systemctl", ["--user", ...args], { timeout: 15000, env: { PATH: "/usr/bin", XDG_RUNTIME_DIR: manager } }).toString().trim();
const pid = () => Number(systemctl("show", name, "-p", "MainPID", "--value"));
const layout = () => JSON.parse(run("hyprctl", "-j", "monitors", "all")).filter((m) => !m.disabled).map((m) => m.name).join();
const isLocked = () => run("hyprctl", "locked") === "true";

let failed = 0;
const until = async (what, limit, done) => {
  const start = performance.now();
  while (performance.now() < start + limit) {
    if (await done()) return console.log(`ok     ${what} (${((performance.now() - start) / 1000).toFixed(1)} s)`);
    await wait(100);
  }
  failed++;
  console.log(`FAILED ${what} within ${limit / 1000} s: screens ${layout()}, ${isLocked() ? "" : "not "}locked`);
};

let viewer;
try {
  // Nothing of the real session may be left in its environment.
  const environment = ["PATH", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "XDG_DATA_HOME", "XCURSOR_PATH", "DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"]
    .map((key) => `Environment="${key}=${process.env[key]}"\n`).join("");
  mkdirSync(join(units, `${name}.service.d`), { recursive: true });
  writeFileSync(join(units, `${name}.service`), readFileSync(join(here, "../skylight-host.service")));
  writeFileSync(join(units, `${name}.service.d/hidden.conf`), `[Service]\n${environment}Environment="LOCKER=qs -p ${lock}"\nUnsetEnvironment=DISPLAY XDG_SESSION_ID
ExecStart=\nExecStart=${join(here, "../target/release/skylight")} serve virtual 127.0.0.1:${port}\n${process.env.EXTRA ?? ""}\n`);
  systemctl("daemon-reload");
  // Hyprland's configuration may name the theme only for itself, and a service then does not have it in its environment.
  execFileSync("hyprctl", ["eval", 'hl.env("XCURSOR_THEME", "Breeze_Light") hl.env("XCURSOR_SIZE", "32")']);
  const themes = join(process.env.XDG_RUNTIME_DIR, "setcursor");
  writeFileSync(join(process.env.XDG_RUNTIME_DIR, "bin/hyprctl"), `#!/bin/sh\n[ "$1" = setcursor ] && echo "$2 $3" >>${themes}\nexec /usr/bin/hyprctl "$@"\n`, { mode: 0o755 });
  const themeIsBack = () => /skylight-hidden 24\nBreeze_Light 32\n$/.test(readFileSync(themes, "utf8"));
  const before = layout();
  viewer = await startBrowser();
  const isShown = async () => layout() === "SKYLIGHT" && (await viewer.evaluate("document.getElementById('screen').width > 1000 && document.getElementById('message').textContent === ''"));
  const isBack = () => layout() === before && isLocked();
  const watch = async () => {
    systemctl("start", name);
    await wait(1000);
    await viewer.open("about:blank");
    await viewer.open(`https://127.0.0.1:${port}/`);
    await until("the stream runs", 9000, isShown);
  };

  await watch();
  systemctl("stop", name);
  await until("locked and the screens are back after it was stopped", 9000, isBack);
  await until("the cursor theme is back", 1000, themeIsBack);
  run("qs", "-p", lock, "ipc", "call", "lock", "unlock");
  await until("unlocked", 3000, () => !isLocked());

  await watch();
  const first = pid();
  process.kill(first, "SIGKILL");
  await until("locked and the screens are back after a crash", 5000, isBack);
  await until("the cursor theme is back after a crash", 1000, themeIsBack);
  await until("it starts again by itself", 9000, () => pid() && pid() !== first);
  await until("the viewer is back as well", 15000, isShown);
} catch (error) {
  failed++;
  console.log("FAILED", error.stack);
} finally {
  await viewer?.close();
  try { systemctl("stop", name); } catch {}
  await wait(3000); // for what it leaves behind
  rmSync(join(units, `${name}.service`), { force: true });
  rmSync(join(units, `${name}.service.d`), { recursive: true, force: true });
  systemctl("daemon-reload");
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
