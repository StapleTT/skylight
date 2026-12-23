using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.Graphics.Dwm;

namespace Skylight;

/// <summary>Tells when the screen refreshes.</summary>
internal static unsafe class Refresh {
  /// <summary>Seconds between two refreshes.</summary>
  public static double Period => Timing() is { Period: > 0 } timing ? timing.Period : 1 / 60.0;

  /// <summary>The first refresh that starts after a time, or the time itself if that is unknown.</summary>
  public static double After(double time) {
    var (known, period) = Timing();
    return period > 0 ? known + Math.Ceiling((time - known) / period) * period : time;
  }

  private static (double Refresh, double Period) Timing() {
    var info = new DWM_TIMING_INFO { cbSize = (uint)sizeof(DWM_TIMING_INFO) };
    if (PInvoke.DwmGetCompositionTimingInfo(HWND.Null, &info).Failed) return default;
    return (Time.Seconds((long)info.qpcVBlank), Time.Seconds((long)info.qpcRefreshPeriod));
  }
}
