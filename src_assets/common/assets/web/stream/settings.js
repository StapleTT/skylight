// Stream settings: per-browser presets saved by the web UI, URL overrides, and
// the session request built from them.

export const PRESET_KEYS = ["res", "fps", "bitrate"];

// storedSettings merges URL overrides over the presets saved in storage.
export function storedSettings(params, storage) {
  const out = {};
  for (const key of PRESET_KEYS) out[key] = params.get(key) || storage.getItem("skylight." + key) || "";
  return out;
}

// sessionRequest builds the body the host expects. Without a fixed resolution
// the stream matches the screen in device pixels.
export function sessionRequest({ clientID, resumeOnly, sdp, settings, screen, dpr }) {
  const [resW, resH] = (settings.res || "").split("x").map(Number);
  return {
    client_id: clientID,
    resume_only: resumeOnly,
    sdp,
    width: resW || Math.round(screen.width * dpr),
    height: resH || Math.round(screen.height * dpr),
    fps: Number(settings.fps) || 60,
    bitrate_kbps: Number(settings.bitrate) || 0,
  };
}

// Chrome decodes Opus to mono unless the receiver's SDP asks for stereo.
export function preferStereo(sdp) {
  return sdp.replace(/(a=fmtp:\d+ [^\r\n]*useinbandfec=1)(?![^\r\n]*stereo=1)/g, "$1;stereo=1");
}
