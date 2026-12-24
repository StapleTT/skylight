#!/usr/bin/env node
// Are the host's speakers off while somebody watches, and only then? Takes a good minute.
// usage: STILL=1 CHECKER=speakers.mjs stream.sh
import { execFileSync } from "node:child_process";
import { startBrowser, wait } from "./drive.mjs";

const sh = (command) => execFileSync("bash", ["-c", command], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
if (!process.env.PIPEWIRE_RUNTIME_DIR || sh("wpctl inspect @DEFAULT_AUDIO_SINK@ | grep node.name").includes("alsa")) throw new Error("run this with silent.sh");
const link = process.argv[2];
const host = sh(`pgrep -f '^[^ ]*skylight serve [^ ]+ ${new URL(link).host}$'`);
const id = (name) => JSON.parse(sh("pw-dump")).find((n) => n.info?.props?.["node.name"] === name).id;
const muted = (output) => sh(`wpctl get-volume ${output}`).includes("MUTED");
let failed = 0;
const check = (what, ok) => { console.log(ok ? "ok    " : "FAILED", what); if (!ok) failed++; };

const first = id("silent");
sh(`pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=second media.class=Audio/Sink object.linger=true audio.position=[FL FR] }'`);
await wait(500);
const second = id("second");
let browser = await startBrowser();
try {
  check("on before anybody watches", !muted(first) && !muted(second));
  await browser.open(link); await wait(1500);
  check("off while somebody watches", muted(first));
  check("another output is left alone", !muted(second));
  sh(`wpctl set-default ${second}`); await wait(1000);
  check("off after switching to another output", muted(second));
  sh(`wpctl set-mute ${second} 0`); await wait(1000);
  check("can be turned on by hand", !muted(second));
  sh(`wpctl set-mute ${second} 1`);
  await browser.evaluate("setTimeout(() => location.reload(), 50)"); 
  let steady = true;
  for (let i = 0; i < 20; i++) { steady &&= muted(first) && muted(second); await wait(100); }
  check("stay off when the page is loaded again", steady);
  await browser.close();
  await wait(24000);
  check("still off 24 s after the last viewer", muted(first) && muted(second));
  let waited = 24; // it can take a while until the host notices that a browser is gone
  while (waited < 50 && (muted(first) || muted(second))) { await wait(1000); waited++; }
  check(`on again after ${waited} s`, waited >= 29 && waited < 50);

  sh(`wpctl set-mute ${first} 1`); // by the user
  browser = await startBrowser();
  await browser.open(link); await wait(1500);
  check("off for the next viewer", muted(second));
  const silence = (isOn) => browser.evaluate(`fetch("/api/settings", { method: "PUT", headers: { "content-type": "application/json", authorization: "Bearer spike" }, body: '{ "silence": ${isOn} }' }).then((a) => a.status)`);
  check("the setting can be changed", (await silence(false)) === 204); await wait(700);
  check("on at once when they are not to be silent", !muted(second));
  check("what the user muted is left alone", muted(first));
  await silence(true); await wait(700);
  check("off at once when they are again", muted(second));
  sh(`wpctl set-default ${first}`); await wait(1000);
  sh(`kill -KILL ${host}`); await wait(700);
  check("on again when skylight is killed", !muted(second));
  check("what was muted before stays muted", muted(first));
} catch (error) {
  console.log("FAILED", error.stack); failed++;
} finally {
  await browser.close();
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(0);
