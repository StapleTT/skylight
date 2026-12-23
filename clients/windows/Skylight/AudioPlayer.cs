using System.Runtime.InteropServices;
using Skylight.Core;
using Windows.Win32;
using Windows.Win32.Foundation;
using Windows.Win32.Media.Audio;
using Windows.Win32.System.Com;

namespace Skylight;

/// <summary>Plays the host's sound on this PC's default output, and follows it when headphones come and go.</summary>
internal sealed unsafe class AudioPlayer : IDisposable {
  public AudioBuffer Buffer { get; } = new();

  private readonly OpusDecoder decoder = new();
  private readonly AutoResetEvent wanted = new(false);
  private readonly Thread thread;
  private volatile bool stopping;

  public AudioPlayer() {
    thread = new(Run) { Name = "sound", IsBackground = true, Priority = ThreadPriority.Highest };
    thread.Start();
  }

  /// <summary>Decode one packet. Use it from one thread at a time.</summary>
  public void Play(ReadOnlySpan<byte> packet) => decoder.Decode(packet, Buffer.Push);

  private void Run() {
    uint task = 0;
    PInvoke.AvSetMmThreadCharacteristics("Pro Audio", ref task);
    var devices = (IMMDeviceEnumerator)new MMDeviceEnumerator();
    string? problem = null;
    while (!stopping) {
      try {
        PlayOnDefault(devices);
        problem = null;
      } catch (Exception e) when (e is COMException or InvalidCastException) {
        // Without any output, or between two of them.
        if (e.Message != problem) Log.Write($"no sound: {e.Message}");
        problem = e.Message;
        Thread.Sleep(500);
      }
    }
  }

  private static string Default(IMMDeviceEnumerator devices, out IMMDevice device) {
    devices.GetDefaultAudioEndpoint(EDataFlow.eRender, ERole.eConsole, out device);
    device.GetId(out var id);
    try { return id.ToString(); } finally { Marshal.FreeCoTaskMem((nint)id.Value); }
  }

  /// <summary>Play until another output becomes the default.</summary>
  private void PlayOnDefault(IMMDeviceEnumerator devices) {
    var id = Default(devices, out var device);
    device.Activate(typeof(IAudioClient).GUID, CLSCTX.CLSCTX_INPROC_SERVER, null, out var activated);
    var client = (IAudioClient)activated;
    var format = new WAVEFORMATEX {
      wFormatTag = 3 /* WAVE_FORMAT_IEEE_FLOAT */, nChannels = 2, nSamplesPerSec = AudioBuffer.SampleRate, wBitsPerSample = 32,
      nBlockAlign = 8, nAvgBytesPerSec = AudioBuffer.SampleRate * 8,
    };
    // Windows converts to what the output needs.
    client.Initialize(
      AUDCLNT_SHAREMODE.AUDCLNT_SHAREMODE_SHARED,
      PInvoke.AUDCLNT_STREAMFLAGS_EVENTCALLBACK | PInvoke.AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | PInvoke.AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 0, 0, &format, null);
    client.SetEventHandle((HANDLE)wanted.SafeWaitHandle.DangerousGetHandle());
    client.GetBufferSize(out var size);
    var renderId = typeof(IAudioRenderClient).GUID;
    client.GetService(&renderId, out var service);
    var render = (IAudioRenderClient)Marshal.GetObjectForIUnknown((nint)service);
    Marshal.Release((nint)service);
    client.Start();
    try {
      for (var look = Time.Now + 1; !stopping;) {
        wanted.WaitOne(500);
        client.GetCurrentPadding(out var padding);
        var frames = size - padding;
        if (frames > 0) {
          byte* target;
          render.GetBuffer(frames, &target);
          Buffer.Pull(new(target, (int)frames * 2));
          render.ReleaseBuffer(frames, 0);
        }
        if (Time.Now < look) continue;
        look = Time.Now + 1;
        if (Default(devices, out var other) != id) return;
        Marshal.ReleaseComObject(other);
      }
    } finally {
      foreach (var part in new object[] { render, client, device }) Marshal.ReleaseComObject(part);
    }
  }

  public void Dispose() {
    stopping = true;
    wanted.Set();
    thread.Join();
    decoder.Dispose();
    wanted.Dispose();
  }
}
