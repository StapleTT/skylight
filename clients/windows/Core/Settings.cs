using System.Text.Json;

namespace Skylight.Core;

/// <summary>Video bitrates the user can choose from.</summary>
public static class Quality {
  /// <summary>Names and bitrates in kilobits per second, where 0 lets the host choose.</summary>
  public static IReadOnlyList<(string Name, int Kbps)> All { get; } =
    [("Automatic", 0), ("Low (5 Mbps)", 5000), ("Medium (12 Mbps)", 12000), ("High (50 Mbps)", 50000), ("Best (100 Mbps)", 100000)];

  /// <summary>Position of a bitrate in the list, or of Automatic when it is not in there.</summary>
  public static int IndexOf(int kbps) => Math.Max(0, All.ToList().FindIndex(q => q.Kbps == kbps));
}

/// <summary>The user's settings. They apply from the next connection.</summary>
public sealed record Settings {
  public const int MinScrollSpeed = 25, MaxScrollSpeed = 300;

  /// <summary>Video bitrate for hosts without one of their own, or 0 to let the host choose.</summary>
  public int BitrateKbps { get; init; }
  /// <summary>Whether streams start in fullscreen.</summary>
  public bool Fullscreen { get; init; } = true;
  /// <summary>Whether streams start with their statistics on screen.</summary>
  public bool Statistics { get; init; }
  /// <summary>Whether the display stays on during a stream.</summary>
  public bool KeepAwake { get; init; } = true;
  /// <summary>Speed of touchpad scrolling in percent.</summary>
  public int ScrollSpeed { get; init; } = 100;
  /// <summary>Whether this PC plays the host's sound.</summary>
  public bool Sound { get; init; } = true;
  /// <summary>Whether copied text goes to the other side.</summary>
  public bool Clipboard { get; init; } = true;

  /// <summary>Read saved settings. Values that make no sense become the nearest good one.</summary>
  /// <exception cref="JsonException">The text is damaged.</exception>
  public static Settings Parse(string json) {
    var saved = JsonSerializer.Deserialize<Settings>(json) ?? new();
    return saved with { BitrateKbps = Quality.All[Quality.IndexOf(saved.BitrateKbps)].Kbps, ScrollSpeed = Math.Clamp(saved.ScrollSpeed, MinScrollSpeed, MaxScrollSpeed) };
  }

  public string ToJson() => JsonSerializer.Serialize(this);
}
