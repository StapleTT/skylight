// Stream settings: per-browser presets saved by the web UI, URL overrides, and
// the session request built from them.

export const PRESET_KEYS = ["res", "fps", "bitrate"];

// storedSettings merges URL overrides over the presets saved in storage.
export function storedSettings(params, storage) {
  const out = {};
  for (const key of PRESET_KEYS) out[key] = params.get(key) || storage.getItem("skylight." + key) || "";
  return out;
}

// usableHeight leaves out the strip beside a MacBook's notch, which stays black
// in fullscreen. Browsers count it in screen.height and do not report a notch,
// but only these panels are about 1.54:1, and all are 16:10 below it.
export function usableHeight({ width, height }) {
  const ratio = width / height;
  return ratio > 1.53 && ratio < 1.56 ? width / 1.6 : height;
}

// sessionRequest builds the body the host expects. Without a fixed resolution
// the stream matches the usable screen in device pixels.
export function sessionRequest({ clientID, resumeOnly, sdp, settings, screen, dpr }) {
  const [resW, resH] = (settings.res || "").split("x").map(Number);
  const width = resW || Math.round(screen.width * dpr);
  return {
    client_id: clientID,
    resume_only: resumeOnly,
    sdp,
    width,
    height: resH || Math.round(usableHeight(screen) * dpr),
    fps: Number(settings.fps) || 60,
    bitrate_kbps: Number(settings.bitrate) || 0,
    scale: width / screen.width, // keeps the host desktop as large as the local one
  };
}

// Chrome decodes Opus to mono unless the receiver's SDP asks for stereo.
export function preferStereo(sdp) {
  return sdp.replace(/(a=fmtp:\d+ [^\r\n]*useinbandfec=1)(?![^\r\n]*stereo=1)/g, "$1;stereo=1");
}
