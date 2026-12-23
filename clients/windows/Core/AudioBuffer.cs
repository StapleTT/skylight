namespace Skylight.Core;

/// <summary>Smooths out network delays between the decoder and the sound card. Safe to use from two threads.</summary>
/// <remarks>Samples are 48 kHz stereo, and a frame is one sample for each side.</remarks>
public sealed class AudioBuffer {
  /// <summary>What happened since the last look, for the log.</summary>
  public readonly record struct Report(int BufferedFrames, int TargetFrames, int Gaps, int Skips);

  public const int SampleRate = 48000;
  /// <summary>Frames in one packet of 5 ms.</summary>
  public const int PacketFrames = 240;
  private const int Step = PacketFrames * 2 * 2;

  private readonly Lock gate = new();
  private readonly float[] samples;
  private readonly int limit;
  private int start;  // index of the oldest sample
  private int count;
  private int target;  // samples to collect before playing
  private bool playing, ranDry;
  private int silence;  // samples of silence played since running dry
  private int gaps, skips;

  /// <param name="targetFrames">Delay to start with. It grows after each gap, because the network needs more.</param>
  /// <param name="limitFrames">Largest delay.</param>
  public AudioBuffer(int targetFrames = 1920, int limitFrames = 7200) {
    target = targetFrames * 2;
    limit = limitFrames * 2;
    samples = new float[limit * 2];
  }

  /// <summary>Add decoded interleaved samples.</summary>
  public void Push(ReadOnlySpan<float> added) {
    lock (gate) {
      if (added.Length > samples.Length) return;
      if (ranDry) {
        // A short silence was a late packet. After a long one the host simply had nothing to play.
        if (silence < 19200) {
          target = Math.Min(limit, target + Step);
          gaps++;
        }
        ranDry = false;
      }
      // Also catches up when the host's clock runs a little faster than the sound card's.
      // ponytail: skipping can click, every few minutes at worst; resample if anyone hears it.
      if (count + added.Length > Math.Min(samples.Length, target * 2 + Step)) {
        var dropped = Math.Clamp(count + added.Length - target, 0, count);
        start = (start + dropped) % samples.Length;
        count -= dropped;
        skips++;
      }
      foreach (var sample in added) samples[(start + count++) % samples.Length] = sample;
      if (count >= target) playing = true;
    }
  }

  /// <summary>Fill the sound card's buffer, with silence where there is nothing to play. Does not allocate.</summary>
  public void Pull(Span<float> wanted) {
    lock (gate) {
      for (var i = 0; i + 1 < wanted.Length; i += 2) {
        if (playing && count >= 2) {
          wanted[i] = samples[start];
          wanted[i + 1] = samples[start + 1];
          start = (start + 2) % samples.Length;
          count -= 2;
          continue;
        }
        if (playing) {
          playing = false;
          ranDry = true;
          silence = 0;
        }
        wanted[i] = wanted[i + 1] = 0;
        silence += 2;
      }
    }
  }

  public Report TakeReport() {
    lock (gate) {
      var report = new Report(count / 2, target / 2, gaps, skips);
      gaps = skips = 0;
      return report;
    }
  }
}
