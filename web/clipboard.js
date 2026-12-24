// Copies text between the clipboards of host and viewer. What is copied on the host arrives here at once. What is copied
// here goes to the host only with a paste, as browsers do not let a page look at the clipboard at any other time.
const LONGEST = 1 << 20; // bytes, see clipboard.rs

const escape = (text) => text.replaceAll("\\", "\\\\").replaceAll("\n", "\\n").replaceAll("\r", "\\r");
const unescape = (line) => line.replace(/\\(.)/gu, (_, c) => ({ n: "\n", r: "\r" })[c] ?? c);

export class Clipboard {
  known = null; // text that both have
  waiting = null; // text from the host that the browser has not taken yet
  hostIsNewer = false; // something was copied there, and nothing can have been copied here since

  constructor(say, isShared) {
    this.isShared = isShared;
    this.say = say;
    this.stop = new AbortController();
    const on = (type, act) => addEventListener(type, act, { capture: true, signal: this.stop.signal });
    on("focus", () => (this.hostIsNewer = false));
    on("blur", () => (this.waiting = null)); // do not replace what is copied elsewhere from now on
    // Some browsers allow writing only shortly after a click or key press.
    for (const type of ["keydown", "pointerup"]) on(type, () => this.write());
  }

  // `line` is null when the host has something that it does not pass on, like a picture.
  fromHost(line) {
    if (!this.isShared || !document.hasFocus()) return;
    this.hostIsNewer = true;
    this.waiting = line === null ? null : unescape(line);
    this.write();
  }

  async write() {
    const text = this.waiting;
    if (text === null) return;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      return; // the next key or click tries again
    }
    this.known = text;
    if (this.waiting === text) this.waiting = null;
  }

  // Tell the host what was pasted here, unless it has that or something newer.
  toHost(pasted) {
    const text = pasted.replaceAll("\r\n", "\n");
    if (!this.isShared || this.hostIsNewer || !text || text === this.known) return;
    if (new TextEncoder().encode(text).length > LONGEST) return console.warn("clipboard: too long to paste");
    this.known = text;
    this.say(`clipboard ${escape(text)}`);
  }
}
