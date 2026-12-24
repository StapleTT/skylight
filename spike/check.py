#!/usr/bin/env python3
"""Decode a spike recording, check every frame's number and report how long each stage took."""
import csv, os, subprocess, sys
from collections import Counter

BITS, CELL = 24, 24
prefix, fps = sys.argv[1], float(sys.argv[2])
probe = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v", "-show_entries", "stream=width,height", "-of", "csv=p=0",
                        prefix + ".h264"], capture_output=True, text=True, check=True).stdout.split()[0].strip(",")
w, h = map(int, probe.split(",")[:2])


def numbers(y):
    """Frame number in the strip at height y, or None where a cell is neither black nor white."""
    raw = subprocess.run(["ffmpeg", "-v", "error", "-i", prefix + ".h264", "-vf", f"crop={BITS * CELL}:{CELL}:0:{y}:exact=1,format=gray",
                          "-fps_mode", "passthrough", "-f", "rawvideo", "-"], capture_output=True, check=True)
    if raw.stderr:
        print("decoder said:", raw.stderr.decode()[:500])
    size = BITS * CELL * CELL
    out = []
    for at in range(0, len(raw.stdout), size):
        cells = [raw.stdout[at + (CELL // 2) * BITS * CELL + b * CELL + CELL // 2] for b in range(BITS)]
        out.append(None if any(60 < c < 190 for c in cells) else sum((c > 128) << b for b, c in enumerate(cells)))
    return out


top, bottom = numbers(0), numbers(h - CELL)
rows = [{k: int(v) for k, v in r.items()} for r in csv.DictReader(open(prefix + ".csv"))]
commits = {int(r["number"]): int(r["committed"]) for r in csv.DictReader(open(prefix + ".commits.csv"))}
repeats = [i + 1 for i, (a, b) in enumerate(zip(top, top[1:])) if a == b]
assert len(top) == len(rows), f"{len(rows)} frames encoded, {len(top)} decoded"

steps = Counter(b - a for a, b in zip(top, top[1:]) if None not in (a, b))
print(f"{prefix}: {w}x{h}, {len(rows)} frames, {(len(rows) - 1) / (rows[-1]['encoded'] - rows[0]['encoded']) * 1e9:.2f} fps, "
      f"{sum(r['bytes'] for r in rows) * 8 / (len(rows) / fps) / 1e6:.1f} Mbps")
bad = [i for i, p in enumerate(zip(top, bottom)) if None in p or p[0] != p[1]]
if bad:
    print("  bad frames:", ", ".join(f"{i} ({top[i]}/{bottom[i]})" for i in bad[:12]))
print(f"  unreadable {sum(None in p for p in zip(top, bottom))}, torn {sum(a != b for a, b in zip(top, bottom))}, "
      f"repeated {steps[0]} (at {repeats[:8]}), backwards {sum(n for s, n in steps.items() if s < 0)}, skipped {sum((s - 1) * n for s, n in steps.items() if s > 1)}")


def line(name, values):
    v = sorted(values)
    pick = lambda q: v[min(len(v) - 1, int(len(v) * q))]
    print(f"  {name:<28} median {pick(.5):6.2f}  p95 {pick(.95):6.2f}  p99 {pick(.99):6.2f}  max {v[-1]:6.2f}")


ms = lambda a, b: [(r[b] - r[a]) / 1e6 for r in rows[10:]]
line("wait for the copy (ms)", ms("ready", "fenced"))
line("convert and encode (ms)", ms("fenced", "encoded"))
line("ready to bitstream (ms)", ms("ready", "encoded"))
line("app commit to ready (ms)", [(r["ready"] - commits[n]) / 1e6 for r, n in list(zip(rows, top))[10:] if n in commits])
line("app commit to bitstream (ms)", [(r["encoded"] - commits[n]) / 1e6 for r, n in list(zip(rows, top))[10:] if n in commits])
line("frame size (KB)", [r["bytes"] / 1000 for r in rows[10:]])


# Luma PSNR of a few frames against the page as drawn, written by "skylight page".
page = os.path.join(os.path.dirname(prefix), "page.raw")
if os.path.exists(page) and (w, h) == (2940, 1846):
    import numpy as np
    bgr = np.fromfile(page, np.uint8).reshape(h * 2, w, 4)
    scores = []
    for i in range(len(top) // 4, len(top), len(top) // 6):
        raw = subprocess.run(["ffmpeg", "-v", "error", "-i", prefix + ".h264", "-vf", f"select=eq(n\\,{i})", "-frames:v", "1",
                              "-pix_fmt", "yuv420p", "-f", "rawvideo", "-"], capture_output=True, check=True).stdout
        luma = np.frombuffer(raw[: w * h], np.uint8).reshape(h, w)[CELL:-CELL].astype(np.float32)
        at = top[i] * 6 % h
        want = bgr[at + CELL : at + h - CELL, :, :3].astype(np.float32) @ np.float32([0.0722, 0.7152, 0.2126])
        error = np.mean((luma - (16 + 219 * want / 255)) ** 2)
        scores.append(10 * np.log10(255**2 / error))
    line("luma PSNR (dB)", scores)
