using System.Text.Json;

namespace Skylight.Core;

/// <summary>What the user can choose from, the usual one first. The dashboard in the browser offers the same.</summary>
public static class Choices {
  /// <summary>Highest video bitrates in megabits per second. The host goes below them by itself when the network needs it.</summary>
  public static IReadOnlyList<int> Limits { get; } = [50, 20, 10, 5, 2];
  /// <summary>Scaling of windows on a virtual screen in percent, or 0 for that of this PC.</summary>
  public static IReadOnlyList<int> Scales { get; } = [0, 100, 125, 150, 175, 200, 250, 300];

  public static string LimitName(int mbps) => $"{mbps} Mbps";
  public static string ScaleName(int percent) => percent == 0 ? "Like this PC" : $"{percent}%";

  /// <summary>Position of a value, or of the usual one when it is not in the list.</summary>
  public static int IndexOf(this IReadOnlyList<int> list, int value) => Math.Max(0, list.ToList().IndexOf(value));
}

/// <summary>The user's settings. They apply from the next connection.</summary>
public sealed record Settings {
  public const int MinScrollSpeed = 25, MaxScrollSpeed = 300;

  /// <summary>Highest video bitrate for hosts without one of their own.</summary>
  public int LimitMbps { get; init; } = 50;
  /// <summary>Scaling of windows on a virtual screen in percent, or 0 for that of this PC.</summary>
  public int Scale { get; init; }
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
    return saved with { LimitMbps = Choices.Limits[Choices.Limits.IndexOf(saved.LimitMbps)], Scale = Choices.Scales[Choices.Scales.IndexOf(saved.Scale)], ScrollSpeed = Math.Clamp(saved.ScrollSpeed, MinScrollSpeed, MaxScrollSpeed) };
  }

  public string ToJson() => JsonSerializer.Serialize(this);
}
