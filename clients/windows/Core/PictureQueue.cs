namespace Skylight.Core;

/// <summary>Pictures waiting for the screen: normally only the newest.</summary>
/// <remarks>
/// When pictures arrive just as they are due, jitter would make some miss their refresh and the next ones replace them.
/// So after a miss one picture is kept in reserve, until pictures have arrived with time to spare for a second.
/// </remarks>
/// <param name="drop">Called for every picture that will not be shown.</param>
public sealed class PictureQueue<T>(Action<T>? drop = null) {
  private readonly List<(T Picture, double Arrived, double Presented)> waiting = [];
  private double? spareSince;

  public bool IsEmpty => waiting.Count == 0;

  /// <param name="presented">When the host showed it, or not a number for one that only sharpens the picture before it.</param>
  /// <param name="period">Seconds between two refreshes of this screen.</param>
  public void Add(T picture, double time, double presented, double period) {
    // The host's screen may be faster than this one. A turn for each picture would then delay all that follow.
    if (waiting.Count > 0 && !(presented - waiting[^1].Presented > period * 0.75)) Drop(waiting.Count - 1);
    waiting.Add((picture, time, presented));
    if (waiting.Count > 2) Drop();
  }

  /// <summary>The picture to draw now.</summary>
  public bool TryTake(double time, out T picture) {
    picture = default!;
    if (waiting.Count == 0) return false;
    if (waiting.Count == 2 && time - waiting[^1].Arrived > 0.003) {
      spareSince ??= time;
      if (time - spareSince > 1) {
        spareSince = null;
        Drop();
      }
    } else {
      spareSince = null;
    }
    picture = waiting[0].Picture;
    waiting.RemoveAt(0);
    return true;
  }

  public void Clear() {
    while (waiting.Count > 0) Drop();
  }

  private void Drop(int at = 0) {
    drop?.Invoke(waiting[at].Picture);
    waiting.RemoveAt(at);
  }
}
