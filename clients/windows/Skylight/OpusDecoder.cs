using System.Runtime.InteropServices;
using Skylight.Core;
using Vortice.MediaFoundation;
using ResultCode = Vortice.MediaFoundation.ResultCode;

namespace Skylight;

/// <summary>Decodes the host's audio, 48 kHz stereo Opus, with the decoder that comes with Windows. Use it from one thread at a time.</summary>
internal sealed class OpusDecoder : IDisposable {
  private static readonly Guid Decoder = new("63e17c10-2d43-4c42-8fe3-8d8b63e46a6a");  // CLSID_MSOpusDecoder
  private readonly IMFTransform transform;
  private readonly IMFMediaBuffer output;

  public OpusDecoder() {
    MediaFactory.MFStartup(true).CheckError();
    transform = MediaObjects.Create(Decoder);
    using var opus = MediaFactory.MFCreateMediaType();
    opus.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Audio).CheckError();
    opus.Set(MediaTypeAttributeKeys.Subtype, AudioFormatGuids.Opus).CheckError();
    opus.Set(MediaTypeAttributeKeys.AudioSamplesPerSecond, (uint)AudioBuffer.SampleRate).CheckError();
    opus.Set(MediaTypeAttributeKeys.AudioNumChannels, 2u).CheckError();
    transform.SetInputType(0, opus, 0);
    for (var i = 0;; i++) {
      using var type = transform.GetOutputAvailableType(0, i);
      if (type.GetGUID(MediaTypeAttributeKeys.Subtype) != AudioFormatGuids.Float) continue;
      transform.SetOutputType(0, type, 0);
      break;
    }
    transform.ProcessMessage(TMessageType.MessageNotifyBeginStreaming, 0);
    output = MediaFactory.MFCreateMemoryBuffer(Math.Max(transform.GetOutputStreamInfo(0).Size, 5760 * 2 * sizeof(float)));  // the longest packet has 120 ms
  }

  /// <summary>Decode one packet. A damaged one is skipped.</summary>
  /// <param name="packet">Opus packet.</param>
  /// <param name="onSamples">Gets the interleaved samples, valid during the call.</param>
  public unsafe void Decode(ReadOnlySpan<byte> packet, Action<ReadOnlySpan<float>> onSamples) {
    if (packet.IsEmpty) return;
    using var buffer = MediaFactory.MFCreateMemoryBuffer(packet.Length);
    buffer.Lock(out var target, out _, out _);
    packet.CopyTo(new((void*)target, packet.Length));
    buffer.Unlock();
    buffer.CurrentLength = packet.Length;
    using var sample = MediaFactory.MFCreateSample();
    sample.AddBuffer(buffer);
    try {
      transform.ProcessInput(0, sample, 0);
      while (true) {
        using var decoded = MediaFactory.MFCreateSample();
        output.CurrentLength = 0;
        decoded.AddBuffer(output);
        var result = new OutputDataBuffer { Sample = decoded };
        var status = transform.ProcessOutput(ProcessOutputFlags.None, 1, ref result, out _);
        result.Events?.Dispose();
        if (status == ResultCode.TransformNeedMoreInput) return;
        status.CheckError();
        output.Lock(out var samples, out _, out var size);
        onSamples(new((void*)samples, size / sizeof(float)));
        output.Unlock();
      }
    } catch (SharpGen.Runtime.SharpGenException) {
      transform.ProcessMessage(TMessageType.MessageCommandFlush, 0);
    }
  }

  public void Dispose() {
    output.Dispose();
    transform.Dispose();
  }
}

/// <summary>Creates parts of Windows' media library.</summary>
internal static partial class MediaObjects {
  public static IMFTransform Create(Guid type) {
    Marshal.ThrowExceptionForHR(CoCreateInstance(type, 0, 1 /* CLSCTX_INPROC_SERVER */, typeof(IMFTransform).GUID, out var created));
    return new(created);
  }

  // The library's pointer types do not go with the generated declaration.
  [LibraryImport("ole32.dll")]
  private static partial int CoCreateInstance(in Guid type, nint outer, uint context, in Guid asInterface, out nint created);
}
