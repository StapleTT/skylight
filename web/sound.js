// Plays the host's sound: decodes the packets in order and hands them to speaker.js, which runs on the audio thread.
const RATE = 48000;
const PACKET = 10; // milliseconds
const LATE = 3; // packets that may overtake one before it counts as lost, or more while enough sound is waiting

export class Sound {
  context = null;
  waiting = new Map();
  next = null; // sequence of the packet to decode next
  report = null; // what speaker.js said last

  constructor(button) {
    this.button = button;
    if (!globalThis.AudioDecoder || !globalThis.AudioWorkletNode) return;
    this.context = new AudioContext({ sampleRate: RATE, latencyHint: "interactive" });
    this.start().catch((error) => console.warn("sound:", error.message));
    // Browsers play nothing before the first click or key press on a page.
    const resume = () => this.context.state === "suspended" && this.context.resume();
    for (const type of ["pointerdown", "keydown"]) addEventListener(type, resume, true);
    button.onclick = () => document.getElementById("stage").focus(); // or keys would go to the button
    this.context.onstatechange = () => (button.hidden = this.context.state !== "suspended");
  }

  // For a new connection, whose packets are counted from the start again.
  restart(clock) {
    this.clock = clock;
    this.next = null;
    this.waiting.clear();
    this.speaker?.port.postMessage({});
  }

  async start() {
    await this.context.audioWorklet.addModule("/speaker.js");
    this.speaker = new AudioWorkletNode(this.context, "speaker", { numberOfInputs: 0, outputChannelCount: [2] });
    this.speaker.port.onmessage = ({ data }) => (this.report = { ...data, at: performance.now() * 1000 });
    this.speaker.connect(this.context.destination);
  }

  // Takes what one stream brought: a packet, and before it a copy of the previous one in case that was lost.
  add({ sequence, presented, data }) {
    const start = 2 + (data[0] | (data[1] << 8));
    if (start > 2) this.addPacket({ sequence: sequence - 1, presented: presented - PACKET * 1000, data: data.subarray(2, start) });
    this.addPacket({ sequence, presented, data: data.subarray(start) });
  }

  addPacket(packet) {
    if (!this.speaker) return;
    if (this.context.state !== "running") {
      this.button.hidden = false;
      this.next = null;
      return;
    }
    if (this.next === null || packet.sequence > this.next + 100) {
      this.next = packet.sequence;
      this.waiting.clear();
    }
    if (packet.sequence < this.next) return;
    this.waiting.set(packet.sequence, packet);
    if (this.waiting.size > Math.max(LATE, (this.report?.reserve ?? 0) / PACKET)) this.next = Math.min(...this.waiting.keys());
    for (let ready; (ready = this.waiting.get(this.next)); this.next++) {
      this.waiting.delete(this.next);
      if (this.decoder?.state !== "configured") this.configure();
      this.decoder.decode(new EncodedAudioChunk({ type: "key", timestamp: ready.presented, data: ready.data }));
    }
  }

  configure() {
    this.decoder = new AudioDecoder({
      output: (audio) => {
        const channels = [0, 1].map((planeIndex) => {
          const samples = new Float32Array(audio.numberOfFrames);
          audio.copyTo(samples, { planeIndex, format: "f32-planar" });
          return samples;
        });
        const played = audio.timestamp;
        audio.close();
        this.speaker.port.postMessage({ channels, played }, channels.map((c) => c.buffer));
      },
      error: (error) => console.warn("sound decoder:", error.message), // the next packet sets up a new one
    });
    this.decoder.configure({ codec: "opus", sampleRate: RATE, numberOfChannels: 2 });
  }

  // Milliseconds from playing on the host to playing here, or null while there is nothing to hear.
  delay() {
    if (!this.report?.played || this.clock.offset === null || performance.now() * 1000 - this.report.at > 1e6) return null;
    return (this.report.at + this.clock.offset - this.report.played) / 1000 + (this.context.outputLatency || this.context.baseLatency || 0) * 1000;
  }
}
