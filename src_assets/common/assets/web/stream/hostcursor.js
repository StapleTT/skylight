// The host's cursor, as seen by the page. skylight sends the host theme's images
// once ("cursors": RGBA pixels per state), then the state under the host pointer
// ("cursor": default, pointer, text, wait, progress). Each state becomes a CSS
// cursor over the video, at the host's cursor size in CSS pixels and sharp on
// HiDPI screens. States without an image use the browser's cursor of that name.

export class HostCursor {
  constructor(video) {
    this.video = video;
    this.css = new Map(); // state -> CSS values, best last
    this.state = "default";
  }

  load(images, size) {
    const dpr = Math.min(4, window.devicePixelRatio || 1);
    this.css.clear();
    for (const [state, c] of Object.entries(images)) {
      const source = rgbaCanvas(c);
      if (!source) continue;
      const k = size / c.width; // image pixels to CSS pixels
      const hot = `${Math.round(c.hot_x * k)} ${Math.round(c.hot_y * k)}`;
      const css = [`url(${scaled(source, size).toDataURL()}) ${hot}, ${state}`];
      if (dpr > 1) css.push(`image-set(url(${scaled(source, Math.round(size * dpr)).toDataURL()}) ${dpr}x) ${hot}, ${state}`);
      this.css.set(state, css);
    }
    this.show(this.state);
  }

  show(state) {
    this.state = state;
    const v = this.video;
    v.style.cursor = "";
    // Browsers ignore a value they can't parse, so the last one that works wins.
    for (const css of this.css.get(state) ?? this.css.get("default") ?? [state]) v.style.cursor = css;
  }
}

// rgbaCanvas turns base64 premultiplied RGBA into a canvas.
export function rgbaCanvas(c) {
  const bytes = Uint8ClampedArray.from(atob(c.rgba), (ch) => ch.charCodeAt(0));
  if (!c.width || !c.height || bytes.length !== c.width * c.height * 4) return null;
  // ImageData is not premultiplied.
  for (let i = 0; i < bytes.length; i += 4) {
    const a = bytes[i + 3];
    if (a && a < 255) for (let j = 0; j < 3; j++) bytes[i + j] = Math.min(255, Math.round((bytes[i + j] * 255) / a));
  }
  const canvas = document.createElement("canvas");
  canvas.width = c.width;
  canvas.height = c.height;
  canvas.getContext("2d").putImageData(new ImageData(bytes, c.width, c.height), 0, 0);
  return canvas;
}

// scaled draws a source into a w-wide canvas, keeping the aspect ratio.
function scaled(source, w) {
  const canvas = document.createElement("canvas");
  canvas.width = w;
  canvas.height = Math.round((source.height * w) / source.width);
  const g = canvas.getContext("2d");
  g.imageSmoothingQuality = "high";
  g.drawImage(source, 0, 0, canvas.width, canvas.height);
  return canvas;
}
