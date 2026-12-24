// Plays the host's screen. The messages are described in src/server.rs.
import { sendInput, toggleFullscreen } from "./input.js";
import { Clipboard } from "./clipboard.js";
import { Sound } from "./sound.js";
import { settings } from "./settings.js";

let screen = document.getElementById("screen"); // replaced once the way to draw is chosen
const message = document.getElementById("message");
const statsBox = document.getElementById("stats");

const stage = document.getElementById("stage");

const HEADER = 28;
// Without an answer for this long, the network or one of the computers was away. A new connection is quicker than finding out.
const SILENCE = 5e6; // microseconds
const STARTING = 20e6; // the same before the first answer, as the host may have to change its screens
const ATTEMPT = 5000; // milliseconds to wait for a connection
const PAUSE = 1000; // milliseconds between two attempts
const now = () => performance.now() * 1000; // microseconds

// For measurements from outside, see spike/browser.mjs.
const hooks = (globalThis.skylight = { onFrame: null, samples: [], told: [], lost: 0 });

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

// A picture that nearly fills the window is shown pixel by pixel, because stretching it a little would blur it. Others fill
// the window as far as their shape allows, see object-fit.
function place() {
  const spare = [stage.clientWidth * devicePixelRatio - screen.width, stage.clientHeight * devicePixelRatio - screen.height];
  const exact = spare.every((pixels) => pixels > -1 && pixels < 32);
  const css = (pixels) => (exact ? `${pixels / devicePixelRatio}px` : "");
  Object.assign(screen.style, { width: css(screen.width), height: css(screen.height), marginLeft: css(spare[0] >> 1), marginTop: css(spare[1] >> 1) });
  showCursor();
}

// Tells the host the size of the window in real pixels, so that a virtual screen fits it.
function followWindow(say) {
  let told = "";
  let timer;
  const tell = () => {
    // Before it is shown, the size it is going to have: a virtual screen takes a moment to change.
    const { width: across, height: down } = window.screen;
    const shown = !stage.closest("[inert]") ? [stage.clientWidth, stage.clientHeight] : willFill ? [across, down] : [innerWidth, innerHeight];
    const [width, height] = shown.map((size) => Math.round(size * devicePixelRatio));
    const size = `screen ${width} ${height} ${settings.scale || devicePixelRatio}`;
    if (size === told || !width || !height) return;
    told = size;
    hooks.told.push(size);
    say(size);
  };
  const changed = () => {
    place();
    clearTimeout(timer);
    timer = setTimeout(tell, 300); // it changes many times while a window is dragged
  };
  addEventListener("resize", changed);
  tell();
  return () => removeEventListener("resize", changed);
}

class Player {
  reported = now() - 5e6; // when statistics last went to the host
  newest = null; // decoded but not drawn yet

  // For a new connection, whose frames are counted from the start again.
  start(say, clock) {
    this.say = say;
    this.clock = clock;
    this.waiting = new Map(); // frames that arrived before one they need
    this.next = null; // sequence of the frame to decode next; null until a key frame
    this.decoding = new Map(); // by sequence, which doubles as the decoder's timestamp
    this.parameters = null;
  }

  // The last picture stays.
  stop() {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    this.newest?.picture.close();
    this.newest = null;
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
      // Not every decoder follows a change of the picture's size by itself.
      const parameters = parametersOf(frame.data);
      const codec = parameters && "avc1." + parameters.slice(2, 8);
      if (codec && (parameters !== this.parameters || this.decoder.state === "closed")) this.configure(codec);
      this.parameters = parameters ?? this.parameters;
    }
    if (this.decoder?.state !== "configured") return;
    this.decoding.set(frame.sequence, frame);
    this.decoder.decode(new EncodedVideoChunk({ type: frame.key ? "key" : "delta", timestamp: frame.sequence, data: frame.data }));
  }

  configure(codec) {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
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
    if (!this.newest) return;
    const { picture, frame } = this.newest;
    this.newest = null;
    this.painter ??= choosePainter(picture);
    if (screen.width !== picture.displayWidth || screen.height !== picture.displayHeight) {
      screen.width = picture.displayWidth;
      screen.height = picture.displayHeight;
      place();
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

// The SPS of an H.264 stream as hexadecimal digits. The 2nd to 4th byte are in its WebCodecs name, such as avc1.640034.
function parametersOf(data) {
  for (let i = 0; i + 6 < data.length; i++) {
    if (data[i] === 0 && data[i + 1] === 0 && data[i + 2] === 1 && (data[i + 3] & 31) === 7) {
      const end = data.findIndex((_, at) => at > i + 6 && data[at] === 0 && data[at + 1] === 0 && data[at + 2] <= 1);
      return [...data.subarray(i + 3, end)].map((b) => b.toString(16).padStart(2, "0")).join("");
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
  if (header.getUint32(4, true) & 8) return receiveCursor(header);
  const isSound = (header.getUint32(4, true) & 4) !== 0;
  if (isSound && !settings.sound) return;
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
let lastCursor = -1;
let cursor = null; // address of its image, or its CSS keyword
let cursorPoints = "";
function receiveCursor(message) {
  const sequence = message.getUint32(0, true);
  if (sequence < lastCursor) return;
  lastCursor = sequence;
  const [width, height, x, y] = [0, 2, 4, 6].map((at) => message.getUint16(HEADER + at, true));
  if (!width) {
    cursor = height ? "" : "none";
    return showCursor();
  }
  const canvas = document.createElement("canvas");
  Object.assign(canvas, { width, height });
  canvas.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(message.buffer, HEADER + 8, width * height * 4), width, height), 0, 0);
  cursor = canvas.toDataURL();
  cursorPoints = [x, y];
  showCursor();
}

// Its pixels are as large as those of the picture.
function showCursor() {
  if (!cursor?.startsWith("data:")) return void (stage.style.cursor = cursor ?? "");
  const { width, height } = getComputedStyle(screen); // unlike its rectangle, not enlarged while the dashboard turns into it
  const density = +Math.max(screen.width / parseFloat(width), screen.height / parseFloat(height)).toFixed(3) || 1;
  const [x, y] = cursorPoints.map((at) => Math.round(at / density));
  stage.style.cursor = `url(${cursor}) ${x} ${y}, auto`; // for a browser that does not know the next one
  if (density !== 1) stage.style.cursor = `image-set(url(${cursor}) ${density}x) ${x} ${y}, auto`;
}

function showStats(player, sound, clock) {
  const heard = sound?.delay() ?? null;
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

// The host ended the stream on purpose, so trying again by itself would be wrong.
class Refused extends Error {}
// The viewer did.
class Left extends Error {}

const visit = crypto.randomUUID(); // by which the host knows this page when it comes back
const player = new Player();
let sound;
let leaving = null; // aborted when the viewer wants to stop
let willFill = false; // the stream will be shown in full screen
let way; // to the stream: its certificate's fingerprint, and the host's address

async function connect() {
  try {
    const answer = await fetch("/way", { cache: "no-store", signal: AbortSignal.timeout(ATTEMPT) });
    way = await answer.json();
  } catch (error) {
    if (!way) throw error; // it rarely changes
  }
  // See src/dashboard.rs for why the name is not good enough. These are names of the own network, or of a private one.
  const host = /^[^.:[]+$|\.(local|ts\.net)$/.test(location.hostname) && way.address ? `${way.address}:${location.port || 443}` : location.host;
  const transport = new WebTransport(`https://${host}/stream`, {
    serverCertificateHashes: [{ algorithm: "sha-256", value: new Uint8Array(way.fingerprint) }],
    congestionControl: "low-latency",
  });
  transport.closed.catch(() => {});
  let timer;
  const late = new Promise((_, reject) => (timer = setTimeout(reject, ATTEMPT, new Error(`The host does not answer on UDP port ${location.port || 443}.`))));
  try {
    await Promise.race([transport.ready, late]);
  } catch (error) {
    transport.close();
    throw error;
  } finally {
    clearTimeout(timer);
  }
  return transport;
}

// Shows the stream until the connection ends, which is always an error. `accepted` is called once the host has let us in.
async function watch(transport, hello, accepted) {
  const control = await transport.createBidirectionalStream();
  const writer = control.writable.getWriter();
  const say = (line) => writer.write(new TextEncoder().encode(line + "\n")).catch(() => {});
  hello.forEach(say);
  const stopFollowing = followWindow(say);

  const clock = new Clock();
  player.start(say, clock);
  lastCursor = -1;
  if (settings.sound) sound ??= hooks.sound = new Sound(document.getElementById("sound"));
  else document.getElementById("sound").hidden = true;
  sound?.restart(clock);
  statsBox.hidden = !settings.stats;

  let end;
  const ended = new Promise((resolve) => (end = resolve));
  let asked = null; // when the first ping without an answer went out
  let isSilent = false;
  const ping = () => {
    const silence = asked === null ? 0 : now() - asked;
    if (silence > (clock.offset === null ? STARTING : SILENCE)) return end();
    if (silence > 2e6 && clock.offset !== null) {
      isSilent = true;
      message.textContent = "The host does not answer…";
    }
    asked ??= now();
    say(`ping ${now()}`);
  };
  for (let i = 0; i < 5; i++) setTimeout(ping, i * 50);
  const timers = [setInterval(ping, 1000), setInterval(() => showStats(player, sound, clock), 500)];

  const clipboard = (hooks.clipboard = new Clipboard(say, settings.clipboard));
  const stopInput = sendInput(stage, () => screen, say, clipboard);
  document.getElementById("fullscreen").onclick = async () => {
    await toggleFullscreen();
    stage.focus();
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
        if (kind === "pong") {
          clock.add(Number(rest[0]), Number(rest[1]));
          asked = null;
          if (isSilent) message.textContent = "";
          isSilent = false;
          accepted();
        } else if (kind === "clipboard") clipboard.fromHost(rest.length ? line.slice(kind.length + 1) : null);
        else if (kind === "bye") {
          reason = rest.join(" ");
          end();
        }
      }
    }
  };
  const receive = async () => {
    for await (const stream of chunks(transport.incomingUnidirectionalStreams)) receiveFrame(stream, player, sound);
  };
  try {
    listen().catch(() => {});
    receive().catch(() => {});
    leaving.signal.addEventListener("abort", end);
    await Promise.race([transport.closed.catch(() => {}), ended]);
    leaving.signal.throwIfAborted();
    throw reason ? new Refused(`The host ended the stream: ${reason}.`) : new Error("The connection to the host was lost.");
  } finally {
    timers.forEach(clearInterval);
    stopInput();
    stopFollowing();
    clipboard.stop.abort();
    player.stop();
    transport.close();
    cursor = null;
    showCursor();
    statsBox.textContent = "";
  }
}

// Waits a moment, or less when things may have changed: the network is back, or somebody looks at the page.
function pause() {
  return new Promise((resolve) => {
    const done = new AbortController();
    const go = () => (done.abort(), resolve());
    setTimeout(go, PAUSE);
    leaving.signal.addEventListener("abort", go, done);
    addEventListener("online", go, done);
    document.addEventListener("visibilitychange", go, done);
  });
}

export const leave = () => leaving?.abort(new Left());

// Shows the stream until `leave` is called. Fails when the host does not want to go on, or cannot be reached at first.
// Nothing is left in #message once there is a picture.
export async function stream(secret, isForFullScreen) {
  willFill = isForFullScreen;
  leaving = new AbortController();
  message.textContent = "Connecting…";
  let wasIn = false;
  for (;;) {
    let isIn = false;
    try {
      const { signal } = leaving;
      const connecting = connect();
      connecting.then((transport) => signal.aborted && transport.close(), () => {});
      const left = new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
      const transport = await Promise.race([connecting, left]);
      message.textContent = "Waiting for the picture…";
      await watch(transport, [secret, `${wasIn ? "return" : "open"} ${visit}`, `limit ${settings.most}`], () => (wasIn = isIn = true));
    } catch (error) {
      if (leaving.signal.aborted) return;
      if (!wasIn || error instanceof Refused) throw error;
      console.warn(error.message);
    }
    message.textContent = "The connection was lost. Connecting again…";
    if (!isIn) await pause();
    if (leaving.signal.aborted) return;
  }
}
