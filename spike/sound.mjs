#!/usr/bin/env node
// Listen to the page while tone.py plays on the host, and look for gaps, noise and delay.
// RECONNECT=1 ends the first connection after a while, so that the page makes a new one.
// TIMELINE=1 prints the state of the buffer all along.
// usage: STILL=1 CHECKER=sound.mjs stream.sh SECONDS
import { spawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { startBrowser, wait } from "./drive.mjs";

if (!process.env.PIPEWIRE_RUNTIME_DIR) throw new Error("run this with silent.sh, or it is loud");
const [link, seconds = "8"] = process.argv.slice(2);
const tone = spawn("python3", ["-I", join(dirname(fileURLToPath(import.meta.url)), "tone.py")], { stdio: ["ignore", "pipe", "ignore"] });
let bursts = "";
tone.stdout.on("data", (d) => (bursts += d));
const { before, open, evaluate, close } = await startBrowser();
try {
  if (process.env.RECONNECT) await before("const Real = WebTransport; globalThis.made = []; globalThis.WebTransport = function (...a) { made.push(new Real(...a)); return made.at(-1); }");
  await open(link);
  await wait(4000);
  if (process.env.RECONNECT) {
    await evaluate("made[0].close()");
    await wait(2000);
    console.log("connections:", await evaluate("made.length"));
  }
  const state = await evaluate(`(async () => {
    const { context, speaker } = skylight.sound;
    if (!speaker) return "no speaker";
    const tap = \`registerProcessor("tap", class extends AudioWorkletProcessor { kept = []; process([input]) {
      if (input[0]) { this.kept.push(input[0].slice(), input[1].slice()); if (this.kept.length === 100) { this.port.postMessage([currentTime + 128 / sampleRate, this.kept]); this.kept = []; } } return true; } })\`;
    await context.audioWorklet.addModule(URL.createObjectURL(new Blob([tap], { type: "text/javascript" })));
    const node = new AudioWorkletNode(context, "tap", { numberOfOutputs: 0 });
    heard = { left: [], right: [], start: null, reports: [] };
    node.port.onmessage = ({ data: [end, blocks] }) => {
      heard.start ??= end - (blocks.length / 2) * 128 / context.sampleRate;
      blocks.forEach((b, i) => (i % 2 ? heard.right : heard.left).push(b));
      heard.reports.push([skylight.sound.report.waiting, skylight.sound.report.reserve, skylight.sound.report.speed, skylight.sound.delay(), skylight.sound.report.dropouts]);
    };
    speaker.connect(node);
    return context.state + ", output latency " + (context.outputLatency * 1000).toFixed(1) + " ms, base " + (context.baseLatency * 1000).toFixed(1);
  })()`);
  console.log("page:", state);
  await wait(Number(seconds) * 1000);
  const result = await evaluate(`(() => {
    const { context, clock } = skylight.sound;
    const join = (blocks) => { const all = new Float32Array(blocks.length * 128); blocks.forEach((b, i) => all.set(b, i * 128)); return all; };
    const left = join(heard.left), right = join(heard.right);
    // What is left of the tone after taking a sine of its own frequency out of every 10 ms.
    let signal = 0, noise = 0, worst = 0, bad = 0;
    for (let at = 0; at + 480 <= left.length; at += 480) {
      let s = 0, c = 0, all = 0;
      for (let i = 0; i < 480; i++) { const a = 2 * Math.PI * 1000 * (at + i) / 48000; s += left[at + i] * Math.sin(a); c += left[at + i] * Math.cos(a); all += left[at + i] ** 2; }
      const tone = (s * s + c * c) / 240, rest = Math.max(0, all - tone);
      signal += tone; noise += rest; worst = Math.max(worst, rest / 480); if (rest > 0.01 * 60 || all < 30) bad++;
    }
    const bursts = [];
    for (let i = 0; i < right.length; i++) if (Math.abs(right[i]) > 0.1) { bursts.push(i); i += 12000; }
    const t = context.getOutputTimestamp();
    const toHost = (i) => ((heard.start + i / 48000 - t.contextTime) * 1000 + t.performanceTime) * 1000 + clock.offset;
    return { length: left.length / 48000, snr: 10 * Math.log10(signal / noise), bad, blocks: Math.floor(left.length / 480), bursts: bursts.map(toHost), report: skylight.sound.report, reports: heard.reports, timeline: heard.reports, stats: document.getElementById("stats").textContent.split("\\n").at(-1) };
  })()`);
  const sent = bursts.split("\n").filter(Boolean).map(Number);
  const delays = result.bursts.map((b) => (b - sent.findLast((s) => s < b)) / 1000).sort((a, b) => a - b);
  const middle = (v) => v.sort((a, b) => a - b)[v.length >> 1];
  console.log(`${result.length.toFixed(1)} s heard, tone ${result.snr.toFixed(1)} dB above the rest, ${result.bad} of ${result.blocks} blocks damaged, ${result.report.dropouts} dropouts, ${result.report.skipped.toFixed(0)} ms skipped`);
  console.log(`burst to ear: ${delays.length} measured, median ${middle(delays)?.toFixed(1)} ms, from ${delays[0]?.toFixed(1)} to ${delays.at(-1)?.toFixed(1)}; the page itself says "${result.stats}"`);
  console.log(`waiting in the page: median ${middle(result.reports.map((r) => r[0])).toFixed(1)} ms, reserve at the end ${result.report.reserve.toFixed(1)}, speed ${Math.min(...result.reports.map((r) => r[2])).toFixed(4)} to ${Math.max(...result.reports.map((r) => r[2])).toFixed(4)}`);
  if (process.env.TIMELINE) for (const [waiting, reserve, speed, delay, dropouts] of result.timeline) console.log(`  waiting ${waiting.toFixed(1).padStart(6)} reserve ${reserve.toFixed(1)} speed ${speed.toFixed(4)} delay ${delay?.toFixed(1)} dropouts ${dropouts}`);
} catch (error) {
  console.log("FAILED", error.stack);
} finally {
  tone.kill();
  await close();
}
process.exit(0);
