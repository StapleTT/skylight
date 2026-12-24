using System.Diagnostics;
using Microsoft.Win32.SafeHandles;
using Windows.Win32;
using Windows.Win32.Foundation;

namespace Skylight;

/// <summary>Seconds on the clock that screens and audio devices also use.</summary>
internal static class Time {
  public static double Now => Seconds(Stopwatch.GetTimestamp());

  /// <summary>Seconds this PC was awake.</summary>
  public static double Awake {
    get {
      PInvoke.QueryUnbiasedInterruptTime(out var ticks);
      return ticks / 1e7;
    }
  }

  public static double Seconds(long ticks) => (double)ticks / Stopwatch.Frequency;
}

/// <summary>Sleeps to within a fraction of a millisecond, unlike <see cref="Thread.Sleep(int)"/>.</summary>
internal sealed class PreciseTimer : IDisposable {
  private readonly SafeFileHandle timer = PInvoke.CreateWaitableTimerEx(
    null, null, PInvoke.CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x100002 /* SYNCHRONIZE | TIMER_MODIFY_STATE */);

  public unsafe void SleepUntil(double time) {
    var due = (long)((Time.Now - time) * 1e7);  // negative means from now on
    var handle = (HANDLE)timer.DangerousGetHandle();
    if (due < 0 && PInvoke.SetWaitableTimer(handle, &due, 0, null, null, false)) PInvoke.WaitForSingleObject(handle, 100);
  }

  public void Dispose() => timer.Dispose();
}
