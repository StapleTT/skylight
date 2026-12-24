// Sends mouse and keyboard to the host. The messages are described in src/server.rs.

// Physical keys: the browser's names for them, and their numbers in linux/input-event-codes.h.
const KEYS = {};
const row = (first, names) => names.split(" ").forEach((name, i) => (KEYS[name] = first + i));
row(1, "Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace");
row(15, "Tab KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft");
row(30, "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash");
row(44, "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock");
row(59, "F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock Numpad7 Numpad8 Numpad9 NumpadSubtract Numpad4 Numpad5 Numpad6 NumpadAdd");
row(79, "Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal");
row(86, "IntlBackslash F11 F12 IntlRo");
row(96, "NumpadEnter ControlRight NumpadDivide PrintScreen AltRight");
row(102, "Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete");
row(113, "AudioVolumeMute AudioVolumeDown AudioVolumeUp");
row(119, "Pause");
row(121, "NumpadComma Lang1 Lang2 IntlYen MetaLeft MetaRight ContextMenu");
row(163, "MediaTrackNext MediaPlayPause MediaTrackPrevious MediaStop");
row(183, "F13 F14 F15 F16 F17 F18 F19 F20 F21 F22 F23 F24");

const BUTTONS = [0x110, 0x112, 0x111, 0x113, 0x114]; // left, middle, right, back, forward
const EXTENT = 65535;

// Browsers keep the system's keys from a page, except some of them in full screen. Otherwise right alt is the host's super
// key, unless the viewer's layout uses it to type.
const hasSystemKeys = () => document.fullscreenElement && navigator.keyboard?.lock;
const nameOf = (event) => (event.code === "AltRight" && event.key === "Alt" && !hasSystemKeys() ? "MetaLeft" : event.code);

// `stage` gets the events, and `picture` returns the element in it that shows the host's screen.
// `clipboard` is told about pasted text.
export function sendInput(stage, picture, say, clipboard) {
  const keys = new Map(); // what each held key was sent as, by its own name
  const buttons = new Set();

  // A key that pastes waits for the browser to hand over its clipboard, so that the host has the text first.
  let waiting = null;
  const finishPaste = () => {
    if (waiting === null) return;
    clearTimeout(waiting);
    waiting = null;
    for (const key of keys.values()) say(`press ${key} 1`); // all, in case a long text took so long that the host let go
  };
  const pastes = ({ key, code, ctrlKey, metaKey, shiftKey, altKey, repeat }) =>
    !repeat && !altKey && ((key.toLowerCase() === "v" && (ctrlKey || metaKey)) || (code === "Insert" && shiftKey));

  const release = () => {
    finishPaste();
    if (!keys.size && !buttons.size) return;
    keys.clear();
    buttons.clear();
    say("release");
  };

  const move = (event) => {
    const { width, height } = picture();
    const box = picture().getBoundingClientRect();
    const scale = Math.min(box.width / width, box.height / height); // the picture keeps its shape, see object-fit
    const along = (at, middle, size) => Math.round(Math.min(1, Math.max(0, (at - middle) / (size * scale) + 0.5)) * EXTENT);
    say(`move ${along(event.clientX, box.x + box.width / 2, width)} ${along(event.clientY, box.y + box.height / 2, height)}`);
  };

  const press = (event, down) => {
    const button = BUTTONS[event.button];
    if (button === undefined || down === buttons.has(button)) return;
    down ? buttons.add(button) : buttons.delete(button);
    move(event);
    say(`button ${button} ${+down}`);
  };

  const type = (event, down) => {
    finishPaste();
    // The way out, for a page that otherwise takes every key.
    if (down && event.ctrlKey && event.altKey && event.shiftKey && (event.code === "KeyF" || event.code === "KeyQ")) {
      event.preventDefault();
      release();
      event.code === "KeyF" ? toggleFullscreen() : stage.blur();
      return;
    }
    const key = keys.get(event.code) ?? KEYS[nameOf(event)];
    if (key === undefined) return;
    const paste = down && pastes(event);
    if (!paste) event.preventDefault();
    if (down === keys.has(event.code)) return; // the host repeats keys itself
    if (!down && event.code.startsWith("Meta")) return release(); // macOS does not tell when other keys were let go meanwhile
    down ? keys.set(event.code, key) : keys.delete(event.code);
    if (paste) waiting = setTimeout(finishPaste, 50); // in case the browser does not paste
    else say(`press ${key} ${+down}`);
  };

  // Pointer events only tell about the first button of several, so buttons come from the mouse events.
  stage.addEventListener("pointermove", move);
  stage.addEventListener("pointerdown", (event) => stage.setPointerCapture(event.pointerId)); // to follow a drag out of the window
  stage.addEventListener("mousedown", (event) => {
    event.preventDefault();
    stage.focus();
    press(event, true);
  });
  stage.addEventListener("mouseup", (event) => {
    event.preventDefault(); // or the back button leaves the page
    press(event, false);
  });
  stage.addEventListener("contextmenu", (event) => event.preventDefault());
  stage.addEventListener("wheel", (event) => {
    event.preventDefault();
    // A notch is 3 lines or about 100 pixels.
    const notch = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 3 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? 1 : 100;
    const [right, down] = [event.deltaX, event.deltaY].map((d) => +Math.max(-100, Math.min(100, d / notch)).toFixed(3));
    say(`scroll ${right} ${down}`);
  }, { passive: false });
  stage.addEventListener("keydown", (event) => type(event, true));
  stage.addEventListener("keyup", (event) => type(event, false));
  const onPaste = (event) => {
    event.preventDefault();
    if (waiting !== null) clipboard.toHost(event.clipboardData.getData("text/plain"));
    finishPaste();
  };
  document.addEventListener("paste", onPaste);
  stage.addEventListener("blur", release);
  addEventListener("blur", release);
  document.addEventListener("visibilitychange", release);

  // Control+W is meant for the host, but not every browser lets a page have it.
  const stay = (event) => (keys.has("ControlLeft") || keys.has("ControlRight")) && event.preventDefault();
  addEventListener("beforeunload", stay);

  // The host lets go of everything when it hears nothing for a second.
  const timer = setInterval(() => (keys.size || buttons.size) && say("hold"), 300);
  stage.focus();
  return () => {
    clearInterval(timer);
    removeEventListener("beforeunload", stay);
    document.removeEventListener("paste", onPaste);
  };
}

export async function toggleFullscreen() {
  if (document.fullscreenElement) return document.exitFullscreen();
  await document.documentElement.requestFullscreen({ navigationUI: "hide" });
  await navigator.keyboard?.lock?.().catch(() => {});
}
