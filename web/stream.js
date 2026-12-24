// Plays the host's screen. The messages are described in src/server.rs.
import { sendInput, toggleFullscreen } from "./input.js";
import { Clipboard } from "./clipboard.js";
import { Sound } from "./sound.js";

let screen = document.getElementById("screen"); // replaced once the way to draw is chosen
const message = document.getElementById("message");
const statsBox = document.getElementById("stats");

const HEADER = 28;
const now = () => performance.now() * 1000; // microseconds

// For measurements from outside, see spike/browser.mjs.
const hooks = (globalThis.skylight = { onFrame: null, samples: [], lost: 0 });

class Clock {
  // Difference between the host's clock and ours, from the ping that came back fastest.
  pings = [];
  offset = null;
  add(sent, host) {
    const received = now();
    this.pings.push({ took: received - sent, offset: host - (sent + received) / 2 });
    if (this.pings.length > 20) this.pings.shift();
    const best = this.pings.reduce((a, b) => (b.took < a.took ? b : a));
    this.offset = best.offset;
    this.roundTrip = best.took;
  }
}

// Two ways to draw a picture. Which one is faster depends on the browser, its decoder and whether it uses the GPU: Firefox
// copies a picture decoded by the GPU back to memory for a 2D canvas, while WebGL without a GPU is slow everywhere. Browsers
// do not say reliably what they use, so try both with the first picture. `finish` waits until the drawing is done.
function choosePainter(picture) {
  const time = (make) => {
    const canvas = document.createElement("canvas");
    canvas.width = picture.displayWidth;
    canvas.height = picture.displayHeight;
    const painter = make(canvas);
    if (!painter) return Infinity;
    const times = [];
    for (let i = 0; i < 4; i++) {
      const before = now();
      painter.paint(picture);
      painter.finish();
      times.push(now() - before);
    }
    painter.discard?.();
    return Math.min(...times); // the first includes setting up
  };
  const times = { webgl: time(webglPainter), "2d": time(plainPainter) };
  const name = times.webgl < times["2d"] ? "webgl" : "2d";
  const canvas = screen.cloneNode(); // a new one, because reading from a canvas can make it slower
  screen.replaceWith(canvas);
  screen = canvas;
  const text = Object.entries(times).map(([key, took]) => `${key} ${(took / 1000).toFixed(1)}`).join(" ms, ") + " ms";
  return { name: `${name}; tried ${text}`, ...(name === "webgl" ? webglPainter : plainPainter)(canvas) };
}

function plainPainter(canvas) {
  const context = canvas.getContext("2d", { alpha: false, desynchronized: true });
  return { paint: (picture) => context.drawImage(picture, 0, 0), finish: () => context.getImageData(0, 0, 1, 1) };
}

function webglPainter(canvas) {
  const gl = canvas.getContext("webgl2", { alpha: false, antialias: false, depth: false, desynchronized: true });
  if (!gl) return null;
  const program = gl.createProgram();
  const add = (type, source) => {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, "#version 300 es\nprecision mediump float;\n" + source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  };
  // One triangle that covers the canvas.
  add(gl.VERTEX_SHADER, `out vec2 at;
    void main() {
      vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1) * 2.0;
      at = vec2(corner.x, 1.0 - corner.y);
      gl_Position = vec4(corner * 2.0 - 1.0, 0, 1);
    }`);
  add(gl.FRAGMENT_SHADER, "in vec2 at; uniform sampler2D picture; out vec4 color; void main() { color = texture(picture, at); }");
  gl.linkProgram(program);
  gl.useProgram(program);
  gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  return {
    paint: (picture) => {
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, picture);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
    finish: () => gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4)),
    discard: () => gl.getExtension("WEBGL_lose_context")?.loseContext(),
  };
}

class Player {
  reported = now() - 5e6; // when statistics last went to the host
  newest = null; // decoded but not drawn yet
  constructor(say, clock) {
    this.say = say;
    this.clock = clock;
    this.waiting = new Map(); // frames that arrived before one they need
    this.next = null; // sequence of the frame to decode next; null until a key frame
    this.decoding = new Map(); // by sequence, which doubles as the decoder's timestamp
  }

  add(frame) {
    if (this.next !== null && frame.sequence < this.next) return;
    this.waiting.set(frame.sequence, frame);
    // A key frame needs nothing before it, so whatever is still missing no longer matters.
    if (frame.key && frame.sequence !== this.next) {
      if (this.next !== null) hooks.lost += frame.sequence - this.next;
      this.next = frame.sequence;
      for (const old of this.waiting.keys()) if (old < this.next) this.waiting.delete(old);
    }
    for (let ready; (ready = this.waiting.get(this.next)); this.next++) {
      this.waiting.delete(this.next);
      this.decode(ready);
    }
  }

  decode(frame) {
    if (frame.key) {
      const codec = codecOf(frame.data);
      if (codec && (codec !== this.codec || this.decoder.state === "closed")) this.configure(codec);
    }
    if (this.decoder?.state !== "configured") return;
    this.decoding.set(frame.sequence, frame);
    this.decoder.decode(new EncodedVideoChunk({ type: frame.key ? "key" : "delta", timestamp: frame.sequence, data: frame.data }));
  }

  configure(codec) {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    this.codec = codec;
    this.decoding.clear();
    this.decoder = new VideoDecoder({
      output: (picture) => this.decoded(picture),
      error: (error) => {
        console.warn("decoder:", error.message);
        this.next = null;
        this.waiting.clear();
        this.say("key");
      },
    });
    this.decoder.configure({ codec, optimizeForLatency: true });
  }

  decoded(picture) {
    const frame = this.decoding.get(picture.timestamp);
    this.decoding.delete(picture.timestamp);
    if (!frame) return picture.close();
    this.say(`decoded ${frame.sequence}`);
    frame.decoded = now();
    hooks.onFrame?.(picture.clone(), frame);
    // Only the newest picture is worth drawing, once per refresh of the display.
    if (this.newest) this.newest.picture.close();
    else requestAnimationFrame((time) => this.draw(time * 1000));
    this.newest = { picture, frame };
  }

  draw(time) {
    const { picture, frame } = this.newest;
    this.newest = null;
    this.painter ??= choosePainter(picture);
    if (screen.width !== picture.displayWidth || screen.height !== picture.displayHeight) {
      screen.width = picture.displayWidth;
      screen.height = picture.displayHeight;
    }
    const before = now();
    this.painter.paint(picture);
    this.paintTook = now() - before;
    this.format = picture.format;
    picture.close();
    message.textContent = "";
    const offset = this.clock.offset;
    if (offset === null || frame.repeat) return;
    const shown = Math.max(time, frame.decoded);
    hooks.samples.push({
      sequence: frame.sequence, bitrate: frame.bitrate, bytes: frame.data.byteLength, presented: frame.presented,
      encode: frame.encoded - frame.presented,
      network: frame.received + offset - frame.encoded,
      decode: frame.decoded - frame.received,
      display: shown - frame.decoded,
      draw: this.paintTook,
      total: shown + offset - frame.presented,
    });
    if (hooks.samples.length > 3600) hooks.samples.shift();
  }
}

// WebCodecs name of an H.264 stream, such as avc1.640034, from its SPS.
function codecOf(data) {
  for (let i = 0; i + 6 < data.length; i++) {
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1 && (data[i + 3] & 31) === 7) {
      return "avc1." + [...data.subarray(i + 4, i + 7)].map((b) => b.toString(16).padStart(2, "0")).join("");
    }
  }
}

async function readAll(stream) {
  const parts = [];
  let length = 0;
  for await (const part of chunks(stream)) {
    parts.push(part);
    length += part.length;
  }
  const all = new Uint8Array(length);
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

// Not every browser can iterate a ReadableStream directly.
async function* chunks(stream) {
  const reader = stream.getReader();
  for (let next; !(next = await reader.read()).done; ) yield next.value;
}

async function receiveFrame(stream, player, sound) {
  let bytes;
  try {
    bytes = await readAll(stream);
  } catch {
    return; // the host gave this frame up
  }
  const received = now();
  if (bytes.length <= HEADER) return;
  const header = new DataView(bytes.buffer);
  if (header.getUint32(4, true) & 8) return showCursor(header);
  const isSound = (header.getUint32(4, true) & 4) !== 0;
  (isSound ? sound : player).add({
    sequence: header.getUint32(0, true),
    key: (header.getUint32(4, true) & 1) !== 0,
    repeat: (header.getUint32(4, true) & 2) !== 0,
    presented: Number(header.getBigUint64(8, true)),
    encoded: Number(header.getBigUint64(16, true)),
    bitrate: header.getUint32(24, true),
    received,
    data: bytes.subarray(HEADER),
  });
}

// The browser draws the host's cursor itself, so it moves without any delay.
// ponytail: a pixel of it is a CSS pixel, so it looks too large from a host with a scaled screen
let lastCursor = -1;
function showCursor(message) {
  const sequence = message.getUint32(0, true);
  if (sequence < lastCursor) return;
  lastCursor = sequence;
  const [width, height, x, y] = [0, 2, 4, 6].map((at) => message.getUint16(HEADER + at, true));
  const stage = document.getElementById("stage");
  if (!width) return void (stage.style.cursor = height ? "" : "none");
  const canvas = document.createElement("canvas");
  Object.assign(canvas, { width, height });
  canvas.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(message.buffer, HEADER + 8, width * height * 4), width, height), 0, 0);
  stage.style.cursor = `url(${canvas.toDataURL()}) ${x} ${y}, auto`;
}

function showStats(player, sound, clock) {
  const heard = sound.delay();
  const soundLine = heard === null ? "" : `\nsound   ${heard.toFixed(1).padStart(5)} ms, ${sound.report.dropouts} dropouts`;
  const since = clock.offset === null ? Infinity : now() + clock.offset - 1e6;
  const recent = hooks.samples.filter((s) => s.presented > since);
  if (!recent.length) return void (statsBox.textContent = "picture not changing" + soundLine);
  const middle = (key) => (recent.map((s) => s[key]).sort((a, b) => a - b)[recent.length >> 1] / 1000).toFixed(1).padStart(5);
  const megabits = (recent.reduce((sum, s) => sum + s.bytes, 0) * 8) / 1e6;
  statsBox.textContent = [
    `${screen.width}x${screen.height}  ${recent.length} fps  ${megabits.toFixed(1)} of ${(recent.at(-1).bitrate / 1000).toFixed(0)} Mbps`,
    `encode  ${middle("encode")} ms`, `network ${middle("network")} ms`, `decode  ${middle("decode")} ms`,
    `display ${middle("display")} ms`, `draw    ${middle("draw")} ms (${player.painter.name.split(";")[0]})`, `total   ${middle("total")} ms`,
  ].join("\n") + soundLine;
  // Now and then also on the host, where a problem is easier to look into.
  if (now() < player.reported + 10e6) return;
  player.reported = now();
  player.say("stats " + statsBox.textContent.replaceAll("\n", ", ").replace(/ +/g, " ").slice(0, 180) + `, ${player.format}, ${player.painter.name}`);
}

async function run() {
  if (!globalThis.WebTransport || !globalThis.VideoDecoder) {
    throw new Error("This browser has no WebTransport or WebCodecs. Try a recent Chrome, Edge or Firefox.");
  }
  const token = location.hash.slice(1);
  if (!token) throw new Error("Open the full link that skylight printed, including the part after #.");
  const fingerprint = new Uint8Array(await (await fetch("/fingerprint")).json());
  const transport = new WebTransport(`https://${location.host}/stream`, {
    serverCertificateHashes: [{ algorithm: "sha-256", value: fingerprint }],
    congestionControl: "low-latency",
  });
  await transport.ready;

  const control = await transport.createBidirectionalStream();
  const writer = control.writable.getWriter();
  const say = (line) => writer.write(new TextEncoder().encode(line + "\n")).catch(() => {});
  say(token);

  const clock = new Clock();
  const player = new Player(say, clock);
  const sound = (hooks.sound = new Sound(clock, document.getElementById("sound")));
  const ping = () => say(`ping ${now()}`);
  for (let i = 0; i < 5; i++) setTimeout(ping, i * 50);
  const timers = [setInterval(ping, 1000), setInterval(() => showStats(player, sound, clock), 500)];

  const clipboard = (hooks.clipboard = new Clipboard(say));
  const stopInput = sendInput(document.getElementById("stage"), () => screen, say, clipboard);
  document.getElementById("fullscreen").onclick = async () => {
    await toggleFullscreen();
    document.getElementById("stage").focus();
  };

  let reason = "";
  const listen = async () => {
    const decoder = new TextDecoder();
    let text = "";
    for await (const part of chunks(control.readable)) {
      text += decoder.decode(part, { stream: true });
      const lines = text.split("\n");
      text = lines.pop();
      for (const line of lines) {
        const [kind, ...rest] = line.split(" ");
        if (kind === "pong") clock.add(Number(rest[0]), Number(rest[1]));
        else if (kind === "clipboard") clipboard.fromHost(rest.length ? line.slice(kind.length + 1) : null);
        else if (kind === "bye") reason = rest.join(" ");
        else if (kind === "size") message.textContent = "Waiting for the picture…";
      }
    }
  };
  const watch = async () => {
    for await (const stream of chunks(transport.incomingUnidirectionalStreams)) receiveFrame(stream, player, sound);
  };
  try {
    listen().catch(() => {});
    watch().catch(() => {});
    await transport.closed.catch(() => {});
    throw new Error(reason ? `The host ended the stream: ${reason}.` : "The connection to the host was lost.");
  } finally {
    timers.forEach(clearInterval);
    stopInput();
    clipboard.stop.abort();
    document.getElementById("stage").style.cursor = "";
    statsBox.textContent = "";
  }
}

run().catch((error) => {
  console.error(error);
  message.textContent = `${error.message} Reload the page to try again.`;
});
