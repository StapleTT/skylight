// Starts and controls the browser of a test.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export const wait = (ms) => new Promise((r) => setTimeout(r, ms));

// A connection that answers numbered calls, which both browsers' protocols are.
async function connect(url, onEvent) {
  const socket = new WebSocket(url);
  await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = () => reject(new Error("no connection to " + url)); });
  let id = 0;
  const calls = new Map();
  socket.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) calls.get(m.id)(m); else onEvent(m);
  };
  return (method, params = {}) => new Promise((resolve, reject) => {
    calls.set(++id, (m) => m.error ? reject(new Error(method + ": " + JSON.stringify(m.error) + (m.message ?? ""))) : resolve(m.result));
    socket.send(JSON.stringify({ id, method, params }));
  });
}

async function brave() {
  const profile = mkdtempSync(join(tmpdir(), "skylight-browser-"));
  const browser = spawn(process.env.BROWSER_BIN ?? "brave", ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`,
    "--ignore-certificate-errors", "--mute-audio", "--autoplay-policy=no-user-gesture-required", ...(process.env.BROWSER_FLAGS?.split(" ") ?? []), "--no-first-run", "--window-size=1600,1000", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
  const close = async () => {
    const gone = new Promise((r) => browser.once("exit", r));
    browser.kill();
    await Promise.race([gone, wait(3000)]);
    await wait(500); // its helper processes still write a little
    rmSync(profile, { recursive: true, force: true }); // made above by mkdtemp
  };
  const port = await new Promise((resolve, reject) => {
    let text = "";
    browser.stderr.on("data", (d) => { text += d; const m = text.match(/ws:\/\/[^:]+:(\d+)/); if (m) resolve(m[1]); });
    const fail = () => reject(new Error("browser did not start: " + text.slice(-500)));
    browser.once("exit", fail);
    setTimeout(fail, 10000);
  }).catch(async (error) => { await close(); throw error; });
  let tab;
  while (!(tab = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((t) => t.type === "page"))) await wait(50); // it comes a little later
  const call = await connect(tab.webSocketDebuggerUrl, (m) => {
    if (m.method === "Runtime.consoleAPICalled") console.log("console:", m.params.args.map((a) => a.value ?? a.description).join(" "));
    else if (m.method === "Runtime.exceptionThrown") console.log("exception:", m.params.exceptionDetails.exception?.description);
  });
  await call("Runtime.enable");
  await call("Page.enable");
  await call("Page.setBypassCSP", { enabled: true }); // sound.mjs adds a script
  return {
    close,
    pid: browser.pid,
    open: (url) => call("Page.navigate", { url }),
    before: (source) => call("Page.addScriptToEvaluateOnNewDocument", { source }),
    evaluate: async (expression, userGesture = false) => {
      const { result, exceptionDetails } = await call("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture });
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description);
      return result.value;
    },
    screenshot: async () => (await call("Page.captureScreenshot")).data,
    resize: (width, height, scale) => call("Emulation.setDeviceMetricsOverride", { width, height, screenWidth: width, screenHeight: height, deviceScaleFactor: scale, mobile: false }),
  };
}

// A Firefox that somebody else started with --remote-debugging-port and forwarded here, see firefox.sh.
async function firefox(port) {
  const call = await connect(`ws://127.0.0.1:${port}/session`, (m) => {
    if (m.method === "log.entryAdded") console.log("console:", m.params.text);
  });
  await call("session.new", { capabilities: { alwaysMatch: { acceptInsecureCerts: true } } });
  await call("session.subscribe", { events: ["log.entryAdded"] });
  const { context } = (await call("browsingContext.getTree")).contexts[0];
  return {
    close: () => call("browser.close").catch(() => {}),
    before: (source) => call("script.addPreloadScript", { functionDeclaration: `() => { ${source} }` }),
    open: (url) => call("browsingContext.navigate", { context, url, wait: "complete" }),
    evaluate: async (expression, userActivation = false) => {
      const answer = await call("script.evaluate", { expression: `(async () => JSON.stringify(await (${expression})))()`, target: { context }, awaitPromise: true, userActivation });
      if (answer.exceptionDetails) throw new Error(answer.exceptionDetails.text);
      return answer.result.value && JSON.parse(answer.result.value);
    },
    screenshot: async () => (await call("browsingContext.captureScreenshot", { context })).data,
    resize: (width, height, devicePixelRatio) => call("browsingContext.setViewport", { context, viewport: { width, height }, devicePixelRatio }),
  };
}

// Unless told otherwise, it is paired with a host that has devices.json, and goes straight to the stream.
export const PAIRED = `try { localStorage.setItem("skylight", "spike"); } catch {}`; // about:blank has none
export async function startBrowser({ isPaired = true } = {}) {
  const browser = await (process.env.FIREFOX_PORT ? firefox(process.env.FIREFOX_PORT) : brave());
  if (!isPaired) return browser;
  await browser.before(PAIRED);
  return { ...browser, open: (url) => browser.open(url.startsWith("https:") ? url + "#stream" : url) };
}
