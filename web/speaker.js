// Runs on the browser's audio thread. Keeps as little sound waiting as the network allows: the lowest level of the last
// second should be a small reserve. More is worked off by playing slightly faster, less is built up by playing slower, which
// also makes up for the clocks of the two computers. All lengths are in samples, 48 to a millisecond.
const SIZE = 48000;
const PACKET = 480;
const LEAST_RESERVE = 240;
const MOST_RESERVE = 4800;
const TOO_MUCH = 7200; // skip ahead at once
const MUCH = 1920; // skip ahead when it stays for a second, as catching up would take long
const CHANGE = 0.002; // of the speed; not audible
const START = 3; // seconds in which the page is still busy starting, so that dropouts say nothing about the network

class Speaker extends AudioWorkletProcessor {
  buffer = [new Float32Array(SIZE), new Float32Array(SIZE)];
  written = 0;
  position = 0; // where to play, with a fraction
  playing = false;
  ranOut = -Infinity; // time of the last dropout
  reserve = LEAST_RESERVE;
  lowest = Infinity;
  speed = 1;
  blocks = 0;
  dropouts = 0;
  skipped = 0;
  marks = []; // where each packet starts, and when the host played it

  constructor() {
    super();
    this.port.onmessage = ({ data: { channels, played } }) => {
      if (!channels) {
        // A new connection. The gap before it says nothing about the network.
        this.position = this.written;
        this.playing = false;
        this.ranOut = -Infinity;
        return;
      }
      const length = channels[0].length;
      for (let c = 0; c < 2; c++) {
        const at = this.written % SIZE;
        const first = Math.min(length, SIZE - at);
        this.buffer[c].set(channels[c].subarray(0, first), at);
        this.buffer[c].set(channels[c].subarray(first), 0);
      }
      this.marks.push([this.written, played]);
      this.written += length;
      // Sound that stops for a moment and goes on came too late. After a longer time it was silence.
      if (!this.playing && currentTime - this.ranOut < 0.1 && currentTime > START) {
        const late = (currentTime - this.ranOut) * 48000;
        this.ranOut = -Infinity;
        this.dropouts++;
        this.reserve = Math.min(this.reserve + Math.max(late, PACKET / 2), MOST_RESERVE);
      }
      if (this.written - this.position > this.reserve + TOO_MUCH) {
        const to = this.written - this.reserve - PACKET;
        this.skipped += to - this.position;
        this.position = to;
      }
    };
  }

  process(_, [output]) {
    const length = output[0].length;
    if (!this.playing && this.written - this.position >= this.reserve + PACKET) {
      this.position = this.written - this.reserve - PACKET; // what piled up before would only be a delay
      this.playing = true;
      this.lowest = Infinity;
      this.speed = 1;
    }
    if (this.playing) {
      // Four samples around each position are needed, see below.
      if (this.written - this.position < length * this.speed + 3) {
        this.playing = false;
        this.ranOut = currentTime;
      } else {
        for (let c = 0; c < 2; c++) {
          const from = this.buffer[c];
          for (let i = 0; i < length; i++) {
            // A cubic curve through the samples, as a straight line would dull the sound.
            const at = this.position + i * this.speed;
            const n = Math.floor(at);
            const t = at - n;
            const [a, b, d, e] = [from[(n + SIZE - 1) % SIZE], from[n % SIZE], from[(n + 1) % SIZE], from[(n + 2) % SIZE]];
            output[c][i] = b + 0.5 * t * (d - a + t * (2 * a - 5 * b + 4 * d - e + t * (3 * (b - d) + e - a)));
          }
        }
        this.position += length * this.speed;
        this.lowest = Math.min(this.lowest, this.written - this.position);
      }
    }
    if (++this.blocks % 375 === 0) {
      // Every second. The reserve shrinks to a quarter in five minutes, as the network may be better now.
      if (this.playing && this.lowest < Infinity) {
        let surplus = (this.lowest - this.reserve) / 48000;
        if (surplus * 48000 > MUCH) {
          this.position += surplus * 48000;
          this.skipped += surplus * 48000;
          surplus = 0;
        }
        this.speed = Math.abs(surplus) < 0.001 ? 1 : 1 + Math.max(-CHANGE, Math.min(CHANGE, surplus));
      }
      this.lowest = Infinity;
      if (this.blocks % 3750 === 0) this.reserve = Math.max(this.reserve * 0.95, LEAST_RESERVE);
    }
    if (this.blocks % 75 === 0) {
      while (this.marks.length > 1 && this.marks[1][0] <= this.position) this.marks.shift();
      const [start, time] = this.marks[0] ?? [];
      this.port.postMessage({
        played: this.playing && time !== undefined ? time + ((this.position - start) / 48000) * 1e6 : null,
        waiting: (this.written - this.position) / 48, reserve: this.reserve / 48, speed: this.speed, dropouts: this.dropouts, skipped: this.skipped / 48,
      });
    }
    return true;
  }
}

registerProcessor("speaker", Speaker);
