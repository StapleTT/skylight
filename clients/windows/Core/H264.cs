namespace Skylight.Core;

/// <summary>Reads what the app needs to know about an H.264 stream before decoding it.</summary>
public static class H264 {
  /// <summary>Size of the pictures from a key frame on, or null when it does not say.</summary>
  /// <param name="frame">Frame in Annex B format.</param>
  public static (int Width, int Height)? Size(ReadOnlySpan<byte> frame) {
    for (var i = 0; i + 4 < frame.Length; i++) {
      if (frame[i] != 0 || frame[i + 1] != 0 || frame[i + 2] != 1 || (frame[i + 3] & 31) != 7) continue;
      var end = frame[(i + 4)..].IndexOf((ReadOnlySpan<byte>)[0, 0, 1]);
      return Parameters(end < 0 ? frame[(i + 4)..] : frame.Slice(i + 4, end));
    }
    return null;
  }

  /// <summary>Reads a sequence parameter set, see section 7.3.2.1.1 of the standard.</summary>
  private static (int, int)? Parameters(ReadOnlySpan<byte> unit) {
    var bits = new Bits(unit);
    var profile = bits.Read(8);
    bits.Read(16);  // constraints and level
    bits.Number();
    if (profile is 100 or 110 or 122 or 244 or 44 or 83 or 86 or 118 or 128) {
      if (bits.Number() != 1) return null;  // the host only sends 4:2:0
      bits.Number();
      bits.Number();
      bits.Read(1);
      if (bits.Read(1) == 1) return null;  // scaling lists, which the host does not use
    }
    bits.Number();
    switch (bits.Number()) {
      case 0:
        bits.Number();
        break;
      case 1:
        bits.Read(1);
        bits.Number();
        bits.Number();
        for (var left = Math.Min(bits.Number(), 255); left > 0; left--) bits.Number();
        break;
    }
    bits.Number();
    bits.Read(1);
    var width = (bits.Number() + 1) * 16;
    var units = (bits.Number() + 1) * 16;
    var frames = bits.Read(1);
    var height = units * (2 - frames);
    if (frames == 0) bits.Read(1);
    bits.Read(1);
    if (bits.Read(1) == 1) {
      width -= (bits.Number() + bits.Number()) * 2;
      height -= (bits.Number() + bits.Number()) * 2 * (2 - frames);
    }
    return bits.IsGood && width is > 0 and <= 16384 && height is > 0 and <= 16384 ? (width, height) : null;
  }

  private ref struct Bits(ReadOnlySpan<byte> unit) {
    // Without the bytes that keep start codes out of the data.
    private readonly byte[] data = Plain(unit);
    private int at;
    public readonly bool IsGood => at <= data.Length * 8;

    private static byte[] Plain(ReadOnlySpan<byte> unit) {
      List<byte> plain = [];
      for (var i = 0; i < unit.Length; i++) {
        if (i < 2 || unit[i] != 3 || unit[i - 1] != 0 || unit[i - 2] != 0) plain.Add(unit[i]);
      }
      return [.. plain];
    }

    public int Read(int count) {
      var value = 0;
      for (; count > 0; count--, at++) value = value << 1 | (at < data.Length * 8 ? data[at / 8] >> (7 - at % 8) & 1 : 0);
      return value;
    }

    /// <summary>An Exp-Golomb code.</summary>
    public int Number() {
      var zeros = 0;
      while (zeros < 24 && Read(1) == 0) zeros++;
      return (1 << zeros) - 1 + Read(zeros);
    }
  }
}
