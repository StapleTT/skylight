// Pairs this device, starts the stream, lists the paired devices and shows the settings. The requests are described in src/dashboard.rs.
import { toggleFullscreen } from "./input.js";
import { set, settings } from "./settings.js";
import { leave, stream } from "./stream.js";

const SECRET = "skylight"; // where the browser keeps what the host gave this device
const REFRESH = 5000; // milliseconds
const WATCHING = "#stream"; // in the address while the stream is shown, so that a reload or a bookmark goes straight to it
const SETTINGS = "#settings";
const get = (id) => document.getElementById(id);
const canStream = globalThis.WebTransport && globalThis.VideoDecoder;

class Unpaired extends Error {}

async function ask(method, path, body) {
  const secret = localStorage.getItem(SECRET);
  const headers = { ...(secret && { authorization: `Bearer ${secret}` }), ...(body && { "content-type": "application/json" }) };
  let answer;
  try {
    answer = await fetch(`/api/${path}`, { method, headers, body: body && JSON.stringify(body), cache: "no-store", signal: AbortSignal.timeout(8000) });
  } catch {
    throw new Error("The computer does not answer. Check that it is on and skylight is running.");
  }
  const text = await answer.text();
  if (answer.ok) return text && JSON.parse(text);
  let problem = `The computer answered with error ${answer.status}.`;
  try { problem = JSON.parse(text).error; } catch {}
  throw answer.status === 401 ? new Unpaired(problem) : new Error(problem);
}

// The light behind the panel in use. It goes along to the next panel, and fills the page when the stream starts.
const light = get("light");
let view = "loading";
function placeLight() {
  const box = view === "player" ? { left: 0, top: 0, width: innerWidth, height: innerHeight } : get(view).querySelector(".panel").getBoundingClientRect();
  const scrolled = view === "player" ? 0 : scrollY;
  for (const [side, more] of [["left", 0], ["top", scrolled], ["width", 0], ["height", 0]]) light.style[side] = `${box[side] + more}px`;
}
const sizes = new ResizeObserver(placeLight);
for (const box of [document.documentElement, ...document.querySelectorAll(".panel")]) sizes.observe(box);
const setAsleep = (isAsleep) => document.body.classList.toggle("asleep", isAsleep); // the computer is out of reach

let stopping = null;
function show(next) {
  const isPlayer = next === "player";
  view = next;
  get("dashboard").hidden = isPlayer;
  if (next === "pairing") get("stream-problem").textContent = ""; // pairing solves it
  document.body.classList.toggle("open", isPlayer);
  if (isPlayer) scrollTo(0, 0);
  // The dashboard fades out as it was.
  if (!isPlayer) for (const id of ["loading", "pairing", "home", "settings"]) get(id).hidden = id !== next;
  get("open-settings").hidden = next !== "home";
  light.classList.remove("resting");
  light.classList.add("moving");
  clearTimeout(stopping);
  stopping = setTimeout(() => light.classList.remove("moving"), 700);
  placeLight();
}
const isShown = (id) => !get(id).hidden && !get("dashboard").hidden;

// Pairing.

function deviceName() {
  const agent = navigator.userAgent;
  const find = (names) => Object.entries(names).find(([, pattern]) => pattern.test(agent))?.[0];
  const browser = find({ Edge: /Edg\//, Firefox: /Firefox\//, Chrome: /Chrome\//, Safari: /Safari\// }) ?? "Browser";
  const system = find({ iPhone: /iPhone/, iPad: /iPad/, Android: /Android/, Windows: /Windows/, Mac: /Macintosh/, Linux: /Linux/ });
  return system ? `${browser} on ${system}` : browser;
}

function startPairing() {
  localStorage.removeItem(SECRET);
  get("name").value ||= deviceName();
  get("ask").hidden = false;
  get("enter").hidden = true;
  setCode("");
  get("pairing-problem").textContent = "";
  setAsleep(false);
  show("pairing");
}

// Runs what a button does, with the button off meanwhile and the reason shown if it fails.
async function perform(button, problem, act) {
  button.disabled = true;
  problem.textContent = "";
  try {
    await act();
  } catch (error) {
    if (error instanceof Unpaired) startPairing();
    else problem.textContent = error.message;
  } finally {
    button.disabled = false;
  }
}

const showCode = (button) => perform(button, get("pairing-problem"), async () => {
  await ask("POST", "code", {});
  get("ask").hidden = true;
  get("enter").hidden = false;
  setCode("");
  get("code").focus();
});
get("ask").onsubmit = (event) => {
  event.preventDefault();
  showCode(event.submitter);
};
get("again").onclick = (event) => showCode(event.target);

// The field itself is invisible, as each digit has a place of its own.
function setCode(text) {
  const digits = text.replace(/\D/g, "").slice(0, 6);
  get("code").value = digits;
  get("code").parentElement.classList.remove("wrong");
  document.querySelectorAll(".digits b").forEach((place, i) => {
    if (place.textContent !== (digits[i] ?? "")) place.textContent = digits[i] ?? "";
    place.classList.toggle("next", i === Math.min(digits.length, 5));
  });
}
get("code").oninput = ({ target }) => setCode(target.value);
get("enter").onsubmit = (event) => {
  event.preventDefault();
  perform(event.submitter, get("pairing-problem"), async () => {
    const code = get("code").value.replace(/\D/g, "");
    get("code").select();
    const { secret } = await ask("POST", "devices", { code, name: get("name").value }).catch((error) => {
      get("code").parentElement.classList.add("wrong");
      throw error;
    });
    localStorage.setItem(SECRET, secret);
    await refresh();
  });
};

// The dashboard.

function ago(time) {
  const seconds = Math.max(0, Date.now() / 1000 - time);
  const words = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
  if (seconds < 90) return "just now";
  if (seconds < 3600) return words.format(-Math.round(seconds / 60), "minute");
  if (seconds < 86400) return words.format(-Math.round(seconds / 3600), "hour");
  return words.format(-Math.round(seconds / 86400), "day");
}

const element = (tag, properties, ...children) => {
  const made = Object.assign(document.createElement(tag), properties);
  made.append(...children);
  return made;
};

let shownDevices = ""; // so that the list is only made again when it changed, or the focus would be lost
let removing = null; // id of the device whose row asks whether to remove it
function listDevices(devices) {
  const rows = devices.map((device) => {
    const when = device.watching ? "Watching now" : `Last used ${ago(device.used)}`;
    return { ...device, when: device.own ? `This device. ${when}` : when, asks: device.id === removing };
  });
  const text = JSON.stringify(rows);
  if (text === shownDevices) return;
  shownDevices = text;
  const again = () => listDevices(devices);
  get("devices").replaceChildren(...rows.map((device) => {
    const change = (id) => () => {
      removing = id;
      again();
      (get("devices").querySelector(".keep") ?? get(`remove-${device.id}`))?.focus();
    };
    const className = `${device.watching ? "watching" : ""} ${/iPhone|iPad|Android|Phone/.test(device.name) ? "phone" : ""}`;
    if (!device.asks) {
      return element("li", { className },
        element("div", {}, element("div", { className: "name", textContent: device.name }), element("div", { className: "when", textContent: device.when })),
        element("button", { id: `remove-${device.id}`, textContent: "Remove", ariaLabel: `Remove ${device.name}`, onclick: change(device.id) }));
    }
    const remove = async () => {
      await ask("DELETE", `devices/${device.id}`);
      removing = null;
      await refresh();
    };
    return element("li", { className },
      element("div", {}, element("div", { className: "name", textContent: `Remove ${device.name}?` }), element("div", { className: "when", textContent: "It is cut off at once, and needs a new code to come back." })),
      element("div", { className: "buttons" },
        element("button", { className: "danger", textContent: "Remove", onclick: ({ target }) => perform(target, get("home-problem"), remove) }),
        element("button", { className: "keep", textContent: "Keep", onclick: change(null) })));
  }));
}

async function refresh() {
  let status, error;
  try {
    status = await ask("GET", "status");
  } catch (problem) {
    error = problem;
  }
  if (phase) return; // the stream was started meanwhile
  if (error) {
    if (error instanceof Unpaired) return startPairing();
    setAsleep(true);
    get("host-settings").disabled = true;
    if (isShown("settings")) get("settings-problem").textContent = error.message;
    else if (isShown("home")) {
      get("start").disabled = true;
      get("state").textContent = error.message;
    } else {
      get("loading").querySelector(".lead").textContent = error.message;
      show("loading");
    }
    return;
  }
  const watching = status.devices.find((device) => device.watching);
  get("host").textContent = status.host;
  document.title = `${status.host} – skylight`;
  get("state").textContent = !canStream ? "This browser cannot show the stream. Try a recent Chrome, Edge or Firefox."
    : watching ? `${watching.own ? "This device" : watching.name} is watching now. Starting here ends the stream there.` : "Ready. Nobody is watching.";
  get("start").disabled = !canStream;
  showHostSettings(status);
  listDevices(status.devices);
  setAsleep(false);
  const place = location.hash === SETTINGS ? "settings" : "home";
  if (!isShown(place)) show(place);
}

// Settings. Those of the computer are shown as it last told them, so one that could not be saved goes back.

let hostSettings = null;
let saving = 0; // changes that are not saved yet
let saved = Promise.resolve(); // after those before it
const WAITS = { 10: "Ten seconds", 30: "Half a minute", 60: "A minute", 300: "Five minutes", 600: "Ten minutes" };

const fill = (place, values) => place.querySelectorAll("[name]").forEach((field) => {
  if (field.type === "checkbox") field.checked = values[field.name];
  else field.value = values[field.name];
});
const valueOf = (field) => (field.type === "checkbox" ? field.checked : Number(field.value));

function showHostSettings({ host, virtual, settings: now }) {
  const { lock, wait } = now;
  get("virtual").hidden = !virtual;
  get("virtual").textContent = `The computer's own screens are off while you watch. ${WAITS[wait] ?? `${wait} seconds`} after you leave, ${lock ? "it locks and they come back on" : "they come back on, unlocked"}.`;
  document.querySelectorAll("[data-virtual]").forEach((row) => (row.hidden = !virtual));
  for (const name of [get("host-title"), ...get("host-settings").querySelectorAll("bdi")]) name.textContent = host;
  if (saving) return;
  if (get("host-settings").disabled) get("settings-problem").textContent = "";
  get("host-settings").disabled = false;
  hostSettings = now;
  fill(get("host-settings"), now);
}

fill(get("device-settings"), settings);
get("device-settings").onchange = ({ target }) => set(target.name, valueOf(target));
get("host-settings").onchange = ({ target }) => {
  const wanted = (hostSettings = { ...hostSettings, [target.name]: valueOf(target) });
  saving++;
  get("settings-problem").textContent = "";
  saved = saved.then(() => ask("PUT", "settings", wanted)).catch((error) => {
    get("settings-problem").textContent = `This was not saved. ${error.message}`;
  }).then(() => --saving || refresh());
};
get("open-settings").onclick = () => {
  history.pushState(null, "", SETTINGS);
  show("settings");
  scrollTo(0, 0);
  get("choices").scrollTop = 0;
  get("close-settings").focus({ focusVisible: false });
};
get("close-settings").onclick = () => {
  history.pushState(null, "", location.pathname);
  show("home");
  get("open-settings").focus({ focusVisible: false });
};

get("address").textContent = location.origin;
setInterval(() => ["home", "loading", "settings"].some(isShown) && !document.hidden && refresh(), REFRESH);
document.addEventListener("visibilitychange", () => !document.hidden && (isShown("home") || isShown("settings")) && refresh());

// The stream. It connects while the dashboard is still there, which then turns into the first picture.

let phase = null; // "connecting", "arriving" while the browser changes to full screen, "shown", or "ended" by the host
let morphing = null;

// Between the shape of the panel in use and the whole page, along with the light.
function morph(isOpening) {
  const { top, left, right, bottom } = get(view).querySelector(".panel").getBoundingClientRect();
  const panel = { clipPath: `inset(${top}px ${innerWidth - right}px ${innerHeight - bottom}px ${left}px round 2.75rem)`, backgroundColor: "transparent" };
  const page = { clipPath: "inset(0 round 0)", backgroundColor: "#000" };
  const isStill = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const timing = { duration: isStill ? 1 : 650, easing: "cubic-bezier(0.2, 0, 0, 1)", fill: "backwards" };
  const [from, to] = isOpening ? [panel, page] : [page, panel];
  morphing?.cancel();
  const picture = [{ opacity: 0, scale: 1.08 }, { opacity: 1, scale: 1 }];
  get("screen").animate(isOpening ? picture : picture.reverse(), { ...timing, duration: timing.duration * 0.8, fill: "both" }).finished.then((done) => isOpening && done.cancel(), () => {});
  return (morphing = get("player").animate([from, to], timing));
}

function setConnecting(isConnecting) {
  get("start").classList.toggle("working", isConnecting);
  get("start").disabled = isConnecting;
  get("start-text").textContent = isConnecting ? "Connecting…" : "Start streaming";
  get("cancel").hidden = !isConnecting;
}

async function watch() {
  if (phase === "ended") closePlayer();
  if (phase) return;
  if (view === "settings") show("home");
  phase = "connecting";
  morphing?.finish();
  const player = get("player");
  player.classList.add("arriving");
  [player.hidden, player.inert] = [false, true];
  get("ended").hidden = true;
  get("stream-problem").textContent = "";
  setAsleep(false);
  setConnecting(true);
  let problem = "";
  try {
    // Browsers only allow full screen for a few seconds after a click. Safari on phones never does.
    await stream(localStorage.getItem(SECRET), settings.fullscreen && document.fullscreenEnabled && navigator.userActivation?.isActive !== false);
  } catch (error) {
    console.error(error);
    problem = error.message;
  }
  if (problem && phase === "shown") {
    phase = "ended";
    get("message").textContent = problem;
    get("ended").hidden = false;
    get("retry").focus();
    return;
  }
  if (location.hash === WATCHING) history.replaceState(null, "", location.pathname);
  if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
  closePlayer();
  get("stream-problem").textContent = problem;
  await refresh();
}

// The first picture is there.
async function arrive() {
  phase = "arriving";
  const stage = get("stage");
  stage.onclick = null;
  if (settings.fullscreen && !document.fullscreenElement && document.fullscreenEnabled) {
    // After a reload or a long wait it takes another click.
    const fill = () => toggleFullscreen().catch(() => {});
    await toggleFullscreen().catch(() => (stage.onclick = () => ((stage.onclick = null), document.fullscreenElement || fill())));
  }
  if (phase !== "arriving") return void (document.fullscreenElement && phase === null && document.exitFullscreen());
  phase = "shown";
  morph(true);
  get("player").classList.remove("arriving");
  get("player").inert = false;
  show("player");
  dispatchEvent(new Event("resize")); // for the size of the stage, see stream.js
  stage.focus();
  // The stream then has the GPU for itself.
  morphing.finished.then(() => phase === "shown" && light.classList.add("resting"), () => {});
}

new MutationObserver(() => {
  if (phase !== "connecting") return;
  const text = get("message").textContent;
  if (!text) return arrive();
  if (view === "loading") get("loading").querySelector(".lead").textContent = text;
}).observe(get("message"), { childList: true, characterData: true, subtree: true });

function closePlayer() {
  const player = get("player");
  const wasShown = phase === "shown" || phase === "ended";
  phase = null;
  setConnecting(false);
  player.inert = true;
  if (!wasShown) return void (player.hidden = true);
  show(get("host").textContent ? "home" : "loading"); // as it was last seen, until the computer has answered
  morph(false).finished.then(() => {
    player.hidden = !phase; // or the next stream has begun
    get("screen").getAnimations().forEach((animation) => animation.cancel());
  }, () => {});
}

function stop() {
  history.replaceState(null, "", location.pathname);
  if (phase !== "ended") return leave();
  if (document.fullscreenElement) document.exitFullscreen();
  closePlayer();
  refresh();
}

get("start").onclick = () => {
  history.pushState(null, "", WATCHING);
  watch();
};
get("cancel").onclick = stop;
get("stop").onclick = stop;
get("back").onclick = stop;
get("retry").onclick = watch;
addEventListener("popstate", () => {
  if (location.hash === WATCHING) watch();
  else if (phase) stop();
  else refresh();
});

if (location.hash === WATCHING && localStorage.getItem(SECRET) && canStream) watch();
else refresh();
