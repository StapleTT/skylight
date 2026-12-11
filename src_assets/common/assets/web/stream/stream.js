// Browser stream page. Deliberately framework-free: nothing sits between the
// browser and the media and input paths.

import { Input } from "./input.js";
import { VK } from "./keymap.js";
import { HostCursor } from "./hostcursor.js";
import { WsStream } from "./wsstream.js";
import { sessionRequest, preferStereo, storedSettings } from "./settings.js";

const $ = (id) => document.getElementById(id);
const video = $("video");
const overlay = $("overlay");
const message = $("message");
const connectBtn = $("connect");
const statsEl = $("stats");
const banner = $("banner");
const menu = $("menu");
const soundBtn = $("sound");
const detail = $("detail");
const hint = $("hint");
const toast = $("toast");

// Optional overrides: /stream?fps=60&bitrate=20000&res=1280x720&transport=ws
const params = new URLSearchParams(location.search);
const settings = storedSettings(params, localStorage);
for (const button of menu.querySelectorAll("button[data-act]")) {
  button.hidden = localStorage.getItem("skylight.key." + button.dataset.act) === "off";
}
$("host-name").textContent = location.hostname;

// Transport: WebRTC (UDP, lowest latency) unless it can't connect, e.g.
// through a reverse proxy; then the WebSocket transport, remembered per origin.
const forced = params.get("transport");
if (forced === "ws") localStorage.setItem("skylight.transport", "ws");
if (forced === "webrtc") localStorage.removeItem("skylight.transport");
const useWs = () => localStorage.getItem("skylight.transport") === "ws" || typeof RTCPeerConnection === "undefined";
const PROBE_MS = 4000; // WebRTC gets this long to connect before falling back
const RESUME_MS = 30_000; // the host holds a dropped stream this long

let pc = null;
let ws = null;
let input = null;
let control = null;
const clientID = sessionStorage.getItem("skylight.client") || crypto.randomUUID();
sessionStorage.setItem("skylight.client", clientID);
let reconnectTimer = 0;
let reconnectDeadline = 0;
let statsTimer = 0;
let showStats = false;
let flashTimer = 0;

// Briefly show a floating hint (menu shortcut, pointer locked).
function flash(el, ms) {
  hint.hidden = toast.hidden = true;
  el.hidden = false;
  clearTimeout(flashTimer);
  flashTimer = window.setTimeout(() => { el.hidden = true; }, ms);
}

function show(text, button = "Connect", body = "") {
  message.textContent = text;
  detail.textContent = body;
  connectBtn.textContent = button;
  connectBtn.disabled = false;
  connectBtn.hidden = !button;
  overlay.hidden = false;
}

function stop() {
  clearTimeout(reconnectTimer);
  clearInterval(statsTimer);
  input?.stop();
  input = null;
  pc?.close();
  pc = null;
  ws?.close();
  ws = null;
  menu.hidden = true;
  statsEl.hidden = true;
  hint.hidden = toast.hidden = true;
  soundBtn.hidden = true;
}

// Autoplay with sound needs a user gesture on this page. Without one, start
// muted and offer a button (clicking the video itself would click the host).
function play() {
  video.muted = false;
  video.play().catch(() => {
    video.muted = true;
    video.play().catch(() => {});
    soundBtn.hidden = false;
  });
}
function unmute() {
  if (ws) { void ws.audio.resume(); return; }
  if (!video.muted) return;
  video.muted = false;
  soundBtn.hidden = true;
}
soundBtn.addEventListener("click", unmute);
window.addEventListener("keydown", unmute, { capture: true });

const hostCursor = new HostCursor(video);

const ui = {
  armed: (on) => { banner.hidden = !on || !menu.hidden; },
  modeChanged: (mode) => showMode(mode),
  menuOpen: () => !menu.hidden,
  hotkey: (key) => act(key),
  sendControl: (msg) => {
    if (ws) ws.sendText(msg);
    else if (control?.readyState === "open") control.send(JSON.stringify(msg));
  },
};

function showMode(mode) {
  $("mode").textContent = mode;
  for (const m of ["absolute", "relative"]) menu.querySelector(`[data-act=${m}]`).setAttribute("aria-pressed", String(m === mode));
}
showMode("absolute");

function showKeyboard() {
  const locked = !!document.fullscreenElement && !!navigator.keyboard;
  $("kb-status").textContent = !document.fullscreenElement ? "Go fullscreen to capture all keys" : locked ? "Locked · all keys sent" : "Fullscreen · no keyboard lock";
  $("fs-btn").textContent = document.fullscreenElement ? "Exit fullscreen" : "Fullscreen + keyboard lock";
}
showKeyboard();
document.addEventListener("fullscreenchange", showKeyboard);
document.addEventListener("pointerlockchange", () => { if (document.pointerLockElement) flash(toast, 2200); });

function act(name) {
  switch (name) {
    case "menu":
      menu.hidden = !menu.hidden;
      if (!menu.hidden && document.pointerLockElement) document.exitPointerLock();
      ui.armed(input?.mode === "relative" && !document.pointerLockElement);
      if (!menu.hidden) hint.hidden = true;
      return;
    case "fullscreen": return toggleFullscreen();
    case "stats":
      showStats = !showStats;
      statsEl.hidden = !showStats;
      $("stats-toggle").textContent = showStats ? "Hide corner stats" : "Show corner stats";
      return;
    case "mode": input?.setMode(input.mode === "absolute" ? "relative" : "absolute"); return;
    case "absolute": case "relative": input?.setMode(name); return;
    case "esc": return input?.sendCombo([VK.Escape]);
    case "win": return input?.sendCombo([VK.LWin]);
    case "alttab": return input?.sendCombo([VK.LAlt, VK.Tab]);
    case "altf4": return input?.sendCombo([VK.LAlt, VK.F4]);
    case "cad": return input?.sendCombo([VK.LControl, VK.LAlt, VK.Delete]);
    case "paste": {
      const b = $("paste-btn");
      void input?.uploadClipboard().then((sent) => {
        b.textContent = sent ? "Sent to host ✓" : "Nothing new to send";
        setTimeout(() => { b.textContent = "Send my clipboard to host"; }, 1800);
      });
      return;
    }
    case "disconnect": stop(); show("Disconnected", "Connect"); return;
  }
}

menu.addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (b?.dataset.act) act(b.dataset.act);
});

// Fullscreen plus Keyboard Lock (Chrome/ChromeOS) captures Esc, Alt+Tab and
// OS keys. Without Keyboard Lock (Firefox) use the menu's "Send to host".
async function toggleFullscreen() {
  if (document.fullscreenElement) return document.exitFullscreen();
  await document.documentElement.requestFullscreen({ navigationUI: "hide" });
  await navigator.keyboard?.lock?.().catch(() => {});
}

// Ask the receiver to render frames as soon as they decode.
function lowLatency(receiver) {
  if ("jitterBufferTarget" in receiver) receiver.jitterBufferTarget = 0;
  if ("playoutDelayHint" in receiver) receiver.playoutDelayHint = 0;
}

function waitForIce(conn, ms) {
  return new Promise((resolve) => {
    if (conn.iceGatheringState === "complete") return resolve();
    const t = setTimeout(resolve, ms);
    conn.addEventListener("icegatheringstatechange", () => {
      if (conn.iceGatheringState === "complete") { clearTimeout(t); resolve(); }
    });
  });
}

// Control messages from the host, the same on both transports.
function onControl(msg) {
  if (msg.type === "kicked") { stop(); show("Taken over by another device", "Take it back", "Another device started a stream, so this one ended. Taking it back restarts the stream at this device's resolution."); }
  else if (msg.type === "ended") { stop(); show("Stream ended", "Reconnect", `The stream ended: ${msg.reason}.`); }
  else if (msg.type === "mode") input?.setMode(msg.mode);
  else if (msg.type === "rumble") input?.playRumble(msg.pad, msg.low, msg.high);
  else if (msg.type === "cursors") hostCursor.load(msg.cursors, msg.size);
  else if (msg.type === "cursor") hostCursor.show(msg.state);
  else if (msg.type === "clipboard" || msg.type === "clipboard-ack") input?.onControl(msg);
}

const request = (resumeOnly, sdp = "") => sessionRequest({ clientID, resumeOnly, sdp, settings, screen, dpr: window.devicePixelRatio || 1 });

function connected() {
  reconnectDeadline = 0;
  overlay.hidden = true;
  if (menu.hidden) flash(hint, 5000);
}

// connectWs resolves once the host stream is up (or the host refused it) and
// rejects if the socket drops first.
function connectWs(resumeOnly) {
  const w = new WsStream(request(resumeOnly));
  ws = w;
  video.srcObject = w.stream;
  video.muted = true; // audio plays through the WebSocket transport's AudioContext
  void video.play().catch(() => {});
  const syncSound = () => { if (w === ws) soundBtn.hidden = w.audio.state === "running"; };
  w.audio.onstatechange = syncSound;
  void w.audio.resume();
  syncSound();
  w.onControl = (msg) => { if (w === ws) onControl(msg); };
  return new Promise((resolve, reject) => {
    w.onStarted = () => {
      if (w !== ws) return;
      input = new Input(w, video, ui);
      lastFrames = 0;
      statsTimer = setInterval(() => updateWsStats(w), 1000);
      connected();
      resolve();
    };
    w.onError = (_status, text) => {
      if (w !== ws) return resolve();
      stop();
      show("Could not start", "Retry", text);
      resolve();
    };
    w.onClose = (started) => {
      if (w !== ws) return;
      if (!started) return reject(new Error("the host closed the stream connection"));
      reconnectDeadline = Date.now() + RESUME_MS;
      start(true);
    };
  });
}

// The web UI's CSRF token, needed when the page's origin is not a configured one.
async function csrfToken() {
  const res = await fetch("/api/csrf-token", { credentials: "same-origin" });
  return res.ok ? (await res.json()).csrf_token : "";
}

async function connect(resumeOnly = false) {
  stop();
  connectBtn.disabled = true;
  message.textContent = "Connecting…";
  detail.textContent = "";
  if (useWs()) return connectWs(resumeOnly);

  const conn = new RTCPeerConnection({ iceServers: [] });
  pc = conn;
  conn.addTransceiver("video", { direction: "recvonly" });
  conn.addTransceiver("audio", { direction: "recvonly" });
  const ctl = conn.createDataChannel("control");
  control = ctl;
  // Reliable and ordered: a lost key-up or button-up would leave it stuck.
  const inputDc = conn.createDataChannel("input");
  inputDc.binaryType = "arraybuffer";
  inputDc.onopen = () => { if (conn === pc) input = new Input(inputDc, video, ui); };

  const stream = new MediaStream();
  video.srcObject = stream;
  conn.ontrack = (e) => {
    lowLatency(e.receiver);
    stream.addTrack(e.track);
    if (e.track.kind === "audio") play();
  };
  ctl.onmessage = (e) => { if (conn === pc) onControl(JSON.parse(e.data)); };

  // A fresh stream that never connects means UDP can't reach the host
  // (typically a reverse proxy). A reconnect that fails is just the network.
  let wasConnected = false;
  const fallBack = () => {
    console.info("skylight: WebRTC did not connect, switching to the WebSocket transport");
    localStorage.setItem("skylight.transport", "ws");
    start();
  };
  conn.onconnectionstatechange = () => {
    if (conn !== pc) return;
    clearTimeout(reconnectTimer);
    if (conn.connectionState === "disconnected") {
      reconnectDeadline = Date.now() + RESUME_MS;
      reconnectTimer = window.setTimeout(() => start(true), 6000);
    }
    if (conn.connectionState === "connected") { wasConnected = true; connected(); }
    if (conn.connectionState === "failed") {
      if (!wasConnected && !resumeOnly) fallBack();
      else if (Date.now() < reconnectDeadline) start(true);
      else { stop(); show("Connection lost", "Reconnect", "The host no longer holds the stream. Reconnecting starts a new one."); }
    }
  };

  const offer = await conn.createOffer();
  await conn.setLocalDescription({ type: "offer", sdp: preferStereo(offer.sdp ?? "") });
  await waitForIce(conn, 500);

  const res = await fetch("/api/browser/session", {
    method: "POST",
    credentials: "same-origin",
    headers: { "Content-Type": "application/json", "X-CSRF-Token": await csrfToken() },
    body: JSON.stringify(request(resumeOnly, conn.localDescription?.sdp)),
  });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (resumeOnly && res.status !== 409) throw new Error(body.error || res.statusText);
    stop();
    show("Could not start", "Retry", body.error || res.statusText);
    return;
  }
  await conn.setRemoteDescription({ type: "answer", sdp: body.sdp });
  lastFrames = lastDecodeTime = 0;
  statsTimer = setInterval(() => updateStats(conn), 1000);
  // On a LAN ICE connects in well under a second; don't wait for "failed".
  setTimeout(() => { if (conn === pc && !wasConnected && !resumeOnly) fallBack(); }, PROBE_MS);
}

// Receiver counters start over for each peer connection.
let lastFrames = 0, lastDecodeTime = 0;
async function updateStats(conn) {
  const rows = [];
  let sub = "";
  (await conn.getStats()).forEach((s) => {
    if (s.type === "inbound-rtp" && s.kind === "video") {
      const frames = s.framesDecoded ?? 0;
      const decode = s.totalDecodeTime ?? 0;
      const n = frames - lastFrames;
      const decodeMs = n > 0 ? ((decode - lastDecodeTime) / n) * 1000 : 0;
      lastFrames = frames; lastDecodeTime = decode;
      sub = `${s.frameWidth}×${s.frameHeight} · ${n} fps`;
      rows.push(["Frame rate", `${n} fps`], ["Decode", `${decodeMs.toFixed(1)} ms`], ["Lost", String(s.packetsLost)], ["Dropped", String(s.framesDropped ?? 0)]);
    }
    if (s.type === "candidate-pair" && s.nominated && s.currentRoundTripTime !== undefined) {
      rows.unshift(["RTT", `${(s.currentRoundTripTime * 1000).toFixed(1)} ms`]);
    }
  });
  renderStats(rows, sub);
}

function renderStats(rows, sub) {
  const span = (text, tag = "span") => Object.assign(document.createElement(tag), { textContent: text });
  statsEl.replaceChildren(...rows.flatMap(([k, v]) => [span(k), span(v)]));
  $("grid").replaceChildren(...rows.map(([k, v]) => { const d = span("", "div"); d.append(span(k), span(v, "b")); return d; }));
  $("menu-sub").textContent = sub;
  statsEl.hidden = !showStats;
}

function updateWsStats(w) {
  const n = w.framesDecoded - lastFrames;
  lastFrames = w.framesDecoded;
  renderStats([["Transport", "WebSocket"], ["Frame rate", `${n} fps`], ["Decode queue", String(w.decodeQueue)], ["Dropped", String(w.framesDropped)]],
    video.videoWidth ? `${video.videoWidth}×${video.videoHeight} · ${n} fps` : "");
}

function start(resumeOnly = false) {
  if (!resumeOnly) reconnectDeadline = 0;
  connect(resumeOnly).catch((err) => {
    stop();
    // A WebRTC API error means this browser won't do WebRTC here (disabled,
    // blocked by policy or an extension): use the WebSocket transport.
    if (!useWs() && err instanceof DOMException) {
      console.info("skylight: WebRTC unavailable, switching to the WebSocket transport:", err);
      localStorage.setItem("skylight.transport", "ws");
      return start(resumeOnly);
    }
    if (resumeOnly && Date.now() + 1500 < reconnectDeadline) {
      show("Connection lost", "", `Reconnecting. The stream is held for ${Math.round((reconnectDeadline - Date.now()) / 1000)} s.`);
      reconnectTimer = window.setTimeout(() => start(true), 1500);
    } else show("Connection failed", "Retry", String(err));
  });
}
connectBtn.addEventListener("click", () => start());
start(); // the click that opened this page is the "one click"
