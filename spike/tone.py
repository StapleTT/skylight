#!/usr/bin/env python3
"""Play a tone on the left, and a burst every half second on the right. Prints when each burst was handed to PipeWire, in microseconds."""
import array, math, subprocess, sys, time

BLOCK = 240
play = subprocess.Popen(["pw-play", "--raw", "--rate=48000", "--channels=2", "--format=f32", "--latency=240", "-"], stdin=subprocess.PIPE)
start, number = time.monotonic(), 0
try:
    while True:
        first = number * BLOCK
        burst = first % 24000 == 0
        samples = array.array("f")
        for i in range(first, first + BLOCK):
            samples.append(0.5 * math.sin(2 * math.pi * 1000 * i / 48000))
            samples.append(0.5 * math.sin(2 * math.pi * 2000 * i / 48000) if burst else 0)
        if burst:
            print(time.monotonic_ns() // 1000, flush=True)
        play.stdin.write(samples.tobytes())
        play.stdin.flush()
        number += 1
        time.sleep(max(0, start + number * BLOCK / 48000 - time.monotonic()))
except (BrokenPipeError, KeyboardInterrupt):
    pass
finally:
    play.kill()
