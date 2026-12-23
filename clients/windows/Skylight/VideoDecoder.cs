using Skylight.Core;
using Vortice.Direct3D11;
using Vortice.MediaFoundation;
using ResultCode = Vortice.MediaFoundation.ResultCode;

namespace Skylight;

/// <summary>Hardware H.264 decoder. Use it from one thread at a time.</summary>
internal sealed class VideoDecoder : IDisposable {
  private static readonly Guid Decoder = new("62ce7e72-4c71-4d20-b15d-452831a87d9d");  // CLSID_MSH264DecoderMFT
  private static readonly Guid LowLatency = new("9c27891a-ed7a-40e1-88e8-b22727a024ee");  // CODECAPI_AVLowLatencyMode
  private readonly IMFDXGIDeviceManager manager;
  private readonly IMFTransform transform;

  static VideoDecoder() => MediaFactory.MFStartup(true).CheckError();

  public VideoDecoder(ID3D11Device device, int width, int height) {
    manager = MediaFactory.MFCreateDXGIDeviceManager();
    manager.ResetDevice(device).CheckError();
    transform = MediaObjects.Create(Decoder);
    transform.Attributes.Set(LowLatency, 1u).CheckError();
    transform.ProcessMessage(TMessageType.MessageSetD3DManager, (nuint)manager.NativePointer);
    using var type = MediaFactory.MFCreateMediaType();
    type.Set(MediaTypeAttributeKeys.MajorType, MediaTypeGuids.Video).CheckError();
    type.Set(MediaTypeAttributeKeys.Subtype, VideoFormatGuids.H264).CheckError();
    type.Set(MediaTypeAttributeKeys.FrameSize, (ulong)width << 32 | (uint)height).CheckError();
    transform.SetInputType(0, type, 0);
    ChooseOutput();
    transform.ProcessMessage(TMessageType.MessageNotifyBeginStreaming, 0);
  }

  /// <summary>Decode one Annex B frame.</summary>
  /// <param name="frame">Encoded frame.</param>
  /// <param name="onPicture">Gets the decoded NV12 texture and its slice, valid during the call.</param>
  /// <returns>False when a keyframe is needed.</returns>
  public bool Decode(ReadOnlySpan<byte> frame, Action<ID3D11Texture2D, uint> onPicture) {
    using var buffer = MediaFactory.MFCreateMemoryBuffer(frame.Length);
    buffer.Lock(out var target, out _, out _);
    unsafe { frame.CopyTo(new((void*)target, frame.Length)); }
    buffer.Unlock();
    buffer.CurrentLength = frame.Length;
    using var sample = MediaFactory.MFCreateSample();
    sample.AddBuffer(buffer);
    try {
      transform.ProcessInput(0, sample, 0);
    } catch (SharpGen.Runtime.SharpGenException e) {
      Log.Write($"decoder refused a frame: {e.Message}");
      transform.ProcessMessage(TMessageType.MessageCommandFlush, 0);
      return false;
    }

    while (true) {
      var output = new OutputDataBuffer();
      var result = transform.ProcessOutput(ProcessOutputFlags.None, 1, ref output, out _);
      output.Events?.Dispose();
      using var decoded = output.Sample;
      if (result == ResultCode.TransformNeedMoreInput) return true;
      if (result == ResultCode.TransformStreamChange) {
        ChooseOutput();
        continue;
      }
      if (result.Failure || decoded == null) {
        Log.Write($"decoder failed: {result}");
        transform.ProcessMessage(TMessageType.MessageCommandFlush, 0);
        return false;
      }
      using var contents = decoded.GetBufferByIndex(0);
      using var surface = contents.QueryInterface<IMFDXGIBuffer>();
      using var texture = new ID3D11Texture2D(surface.GetResource(typeof(ID3D11Texture2D).GUID));
      onPicture(texture, surface.SubresourceIndex);
    }
  }

  private void ChooseOutput() {
    for (var i = 0;; i++) {
      using var type = transform.GetOutputAvailableType(0, i);
      if (type.GetGUID(MediaTypeAttributeKeys.Subtype) != VideoFormatGuids.NV12) continue;
      transform.SetOutputType(0, type, 0);
      return;
    }
  }

  public void Dispose() {
    transform.Dispose();
    manager.Dispose();
  }
}
