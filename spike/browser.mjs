#!/usr/bin/env node
// Open a skylight link in a headless Brave with a throwaway profile (or the Firefox at FIREFOX_PORT), watch for a while and report latency.
// With the test picture ("skylight source") on the host, also check the number in every decoded frame.
// COMMITS names the output of "skylight source", to measure from the moment the app drew.
// CHECK=0 leaves out reading the numbers, which costs a slow browser time.
// usage: browser.mjs LINK [SECONDS] [SCREENSHOT.png]
import { readFileSync, writeFileSync } from "node:fs";
import { startBrowser, wait } from "./drive.mjs";

const [link, seconds = "6", screenshot] = process.argv.slice(2);
const { open, before, evaluate, close, screenshot: capture } = await startBrowser();
// HOLD=1 imitates decoders that give up a picture only once they got the next one, as some hardware ones do.
const hold = Number(process.env.HOLD ?? 0);
if (hold) await before(`globalThis.VideoDecoder = class extends VideoDecoder {
  constructor({ output, error }) { const kept = []; super({ output: (p) => { kept.push(p); if (kept.length > ${hold}) output(kept.shift()); }, error }); }
}`);
try {
  await open(link);
  await wait(2500); // decoder start-up is not what is being measured
  await evaluate(`(() => {
    const read = async (picture, y) => {
      const rect = { x: 0, y, width: 576, height: 24 };
      const bytes = new Uint8Array(picture.allocationSize({ rect }));
      const [luma] = await picture.copyTo(bytes, { rect });
      const step = /^(RGB|BGR)/.test(picture.format) ? 4 : 1; // bytes per pixel; the picture is black and white here
      let number = 0;
      for (let b = 0; b < 24; b++) {
        const level = bytes[luma.offset + 12 * luma.stride + (b * 24 + 12) * step];
        if (level > 60 && level < 190) return null;
        if (level > 128) number |= 1 << b;
      }
      return number;
    };
    skylight.samples.length = 0; skylight.lost = 0; skylight.numbers = [];
    if (${process.env.CHECK !== "0"}) skylight.onFrame = async (picture, frame) => {
      const entry = { sequence: frame.sequence };
      skylight.numbers.push(entry);
      try { entry.top = await read(picture, 0); entry.bottom = await read(picture, picture.codedRect.height - (picture.codedRect.height - picture.visibleRect.height) - 24); }
      catch (e) { entry.error = String(e); }
      picture.close();
    };
  })()`);
  await wait(Number(seconds) * 1000);
  const { samples, numbers, lost, text, size } = await evaluate(`({ samples: skylight.samples, numbers: skylight.numbers.slice(0, -3), lost: skylight.lost,
    text: document.getElementById("message").textContent + " | " + document.getElementById("stats").textContent.replaceAll("\\n", "; "), size: screen.width + "x" + screen.height })`);
  console.log("page:", text);
  if (screenshot) writeFileSync(screenshot, Buffer.from(await capture(), "base64"));
  if (samples.length) {
    console.log(`${samples.length} new frames in ${seconds} s, ${(samples.reduce((s, f) => s + f.bytes, 0) * 8 / seconds / 1e6).toFixed(1)} Mbps, ${lost} lost`);
    if (process.env.TIMELINE) {
      const seconds = Map.groupBy(samples, (s) => Math.floor((s.presented - samples[0].presented) / 1e6));
      for (const [second, all] of seconds) {
        const totals = all.map((s) => s.total / 1000).sort((a, b) => a - b);
        console.log(`  second ${String(second).padStart(2)}: ${String(all.length).padStart(3)} frames, ` +
          `${(all.reduce((sum, s) => sum + s.bytes, 0) * 8 / 1e6).toFixed(1).padStart(5)} of ${(all.at(-1).bitrate / 1000).toFixed(1).padStart(5)} Mbps, ` +
          `delay median ${totals[totals.length >> 1].toFixed(0).padStart(4)} max ${totals.at(-1).toFixed(0).padStart(4)} ms`);
      }
    }
    const commits = process.env.COMMITS && numbers.length;
    if (commits) {
      const drawn = new Map(readFileSync(process.env.COMMITS, "utf8").split("\n").map((l) => l.split(" ").map(Number)));
      const number = new Map(numbers.map((n) => [n.sequence, n.top]));
      for (const s of samples) s.capture = s.presented - drawn.get(number.get(s.sequence));
      for (const s of samples) s.total += s.capture;
      const known = samples.filter((s) => s.capture === s.capture);
      samples.splice(0, samples.length, ...known);
    }
    for (const key of [...(commits ? ["capture"] : []), "encode", "network", "decode", "display", "total"]) {
      const v = samples.map((s) => s[key] / 1000).sort((a, b) => a - b);
      const at = (q) => v[Math.min(v.length - 1, Math.floor(v.length * q))].toFixed(1).padStart(6);
      console.log(`  ${key.padEnd(8)} median ${at(0.5)}  p95 ${at(0.95)}  p99 ${at(0.99)}  max ${at(1)} ms`);
    }
  }
  const errors = numbers.filter((n) => n.error);
  const good = numbers.filter((n) => !n.error);
  const steps = good.slice(1).map((n, i) => n.top - good[i].top);
  console.log(`numbers: ${good.length} read, ${errors.length} errors ${errors[0]?.error ?? ""}, unreadable ${good.filter((n) => n.top === null || n.bottom === null).length}, ` +
    `torn ${good.filter((n) => n.top !== n.bottom).length}, repeated ${steps.filter((s) => s === 0).length}, backwards ${steps.filter((s) => s < 0).length}, ` +
    `skipped ${steps.filter((s) => s > 1).reduce((a, s) => a + s - 1, 0)}`);
} finally {
  await close();
}
process.exit(0);
