using Skylight.Core;
using Vortice;
using Vortice.D3DCompiler;
using Vortice.Direct3D;
using Vortice.Direct3D11;
using Vortice.DXGI;
using Vortice.Mathematics;

namespace Skylight;

/// <summary>A decoded picture on its way to the screen.</summary>
internal sealed class Picture : IDisposable {
  public required ID3D11Texture2D Texture { get; init; }
  public required ID3D11ShaderResourceView Luma { get; init; }
  public required ID3D11ShaderResourceView Chroma { get; init; }
  public required (int Width, int Height) Size { get; init; }
  /// <summary>When the host showed it, on the host's clock, or not a number for one that only got sharper.</summary>
  public double Captured;
  /// <summary>When it was decoded, on this PC's clock.</summary>
  public double Decoded;

  public void Dispose() {
    Luma.Dispose();
    Chroma.Dispose();
    Texture.Dispose();
  }
}

/// <summary>Times of a picture in seconds: captured on the host's clock, the others on this PC's.</summary>
internal readonly record struct Shown(double Captured, double Decoded, double OnScreen);

/// <summary>Where text goes over the picture.</summary>
internal enum TextPlace { Corner, Top }

/// <summary>Draws the newest decoded picture at the next refresh of the screen, on a thread of its own.</summary>
internal sealed class Renderer : IDisposable {
  private const string Shader = """
    Texture2D<float> luma : register(t0);
    Texture2D<float2> chroma : register(t1);
    SamplerState smooth : register(s0);
    struct Corner { float4 position : SV_Position; float2 uv : TEXCOORD; };
    Corner corner(uint id : SV_VertexID) {
      Corner o;
      o.uv = float2(id & 1, id >> 1);
      o.position = float4(o.uv.x * 2 - 1, 1 - o.uv.y * 2, 0, 1);
      return o;
    }
    // Rec. 709 limited range, which the host encodes.
    float4 picture(Corner i) : SV_Target {
      float y = (luma.Sample(smooth, i.uv) * 255 - 16) / 219;
      float2 c = (chroma.Sample(smooth, i.uv) * 255 - 128) / 224;
      return float4(y + 1.5748 * c.y, y - 0.1873 * c.x - 0.4681 * c.y, y + 1.8556 * c.x, 1);
    }
    Texture2D<float4> label : register(t0);
    // White text on a dark plate with round corners.
    float4 text(Corner i) : SV_Target {
      float2 size;
      label.GetDimensions(size.x, size.y);
      float radius = min(8, size.y / 4);
      float2 past = abs(i.uv * size - size / 2) - size / 2 + radius;
      float inside = saturate(radius - length(max(past, 0)) + 0.5);
      float white = dot(label.Load(int3(i.uv * size, 0)).rgb, 1 / 3.0);  // the text is smoothed for the colors of a screen
      return float4(white, white, white, max(white, 0.7)) * inside;
    }
    """;

  /// <summary>Time set aside for drawing a picture before its refresh, in seconds.</summary>
  /// <remarks>
  /// A picture that is handed over in the last millisecond or so misses its refresh. An Iris Xe draws in about 2.5 ms,
  /// or up to 6 ms when it is still decoding the picture.
  /// </remarks>
  private const double DrawTime = 0.008;

  public ID3D11Device Device { get; }
  /// <summary>Hold this while decoding.</summary>
  /// <remarks>
  /// Decoding while a picture is drawn or handed over delays that picture past its refresh. A picture that is decoded
  /// afterwards loses nothing, because it was too late for this refresh anyway.
  /// </remarks>
  public Lock Graphics { get; } = new();
  /// <summary>Whether the window covers its screen, so that Windows shows the pictures without combining them with the desktop.</summary>
  public volatile bool Fullscreen;
  /// <summary>A picture reached the screen.</summary>
  public event Action<Shown>? PictureShown;

  private readonly ID3D11DeviceContext context;
  private readonly IDXGISwapChain2 swapChain;
  private readonly ID3D11VertexShader vertex;
  private readonly ID3D11PixelShader pixel, textPixel;
  private readonly ID3D11BlendState over;
  private readonly Lock alive = new();  // other threads hold it while they use this, so it is not disposed under them; never taken by the render thread
  private readonly Label?[] labels = new Label?[2];  // by place, guarded by itself
  private readonly ID3D11SamplerState sampler;
  private readonly PictureQueue<Picture> queue;  // guarded by itself
  private readonly Stack<Picture> free = new();  // guarded by `queue`
  private readonly Queue<(uint Count, double Captured, double Decoded)> presented = new();  // render thread only
  private readonly AutoResetEvent arrived = new(false);
  private readonly ID3D11Query drawn;
  private readonly Thread thread;
  private volatile bool stopping;
  private long windowSize;

  private sealed record Label(ID3D11Texture2D Texture, ID3D11ShaderResourceView View, int Width, int Height, double Unit) : IDisposable {
    public void Dispose() {
      View.Dispose();
      Texture.Dispose();
    }
  }

  public Renderer(nint window) {
    D3D11.D3D11CreateDevice(
      (IDXGIAdapter?)null, DriverType.Hardware, DeviceCreationFlags.BgraSupport | DeviceCreationFlags.VideoSupport,
      [FeatureLevel.Level_11_1, FeatureLevel.Level_11_0], out ID3D11Device? device, out ID3D11DeviceContext? immediate).CheckError();
    Device = device!;
    context = immediate!;
    using (var shared = Device.QueryInterface<ID3D11Multithread>()) shared.SetMultithreadProtected(true);  // the decoder uses it too

    using var dxgi = Device.QueryInterface<IDXGIDevice>();
    using var adapter = dxgi.GetAdapter();
    using var factory = adapter.GetParent<IDXGIFactory2>();
    var description = new SwapChainDescription1 {
      Format = Format.B8G8R8A8_UNorm,
      SampleDescription = new(1, 0),
      BufferUsage = Usage.RenderTargetOutput,
      BufferCount = 2,
      Scaling = Scaling.None,
      SwapEffect = SwapEffect.FlipDiscard,
      Flags = SwapChainFlags.FrameLatencyWaitableObject,
    };
    using var first = factory.CreateSwapChainForHwnd(Device, window, description);
    swapChain = first.QueryInterface<IDXGISwapChain2>();
    swapChain.MaximumFrameLatency = 1;
    factory.MakeWindowAssociation(window, WindowAssociationFlags.IgnoreAll);

    vertex = Device.CreateVertexShader(Compiler.Compile(Shader, "corner", "stream", "vs_5_0").Span);
    pixel = Device.CreatePixelShader(Compiler.Compile(Shader, "picture", "stream", "ps_5_0").Span);
    textPixel = Device.CreatePixelShader(Compiler.Compile(Shader, "text", "stream", "ps_5_0").Span);
    over = Device.CreateBlendState(new BlendDescription(Blend.One, Blend.InverseSourceAlpha));
    sampler = Device.CreateSamplerState(new(Filter.MinMagMipLinear, TextureAddressMode.Clamp));
    drawn = Device.CreateQuery(QueryType.Event);
    queue = new(free.Push);
    for (var i = 0; i < 4; i++) free.Push(CreatePicture((16, 16)));  // two wait, one is drawn and one is filled
    thread = new(Run) { Name = "render", IsBackground = true, Priority = ThreadPriority.Highest };
    thread.Start();
  }

  private Picture CreatePicture((int Width, int Height) size) {
    var texture = Device.CreateTexture2D(new Texture2DDescription(Format.NV12, (uint)size.Width, (uint)size.Height, 1, 1, BindFlags.ShaderResource));
    return new() {
      Texture = texture,
      Size = size,
      Luma = Device.CreateShaderResourceView(texture, new(texture, ShaderResourceViewDimension.Texture2D, Format.R8_UNorm)),
      Chroma = Device.CreateShaderResourceView(texture, new(texture, ShaderResourceViewDimension.Texture2D, Format.R8G8_UNorm)),
    };
  }

  /// <summary>Show a picture at the next refresh. Copies it, so the decoder can go on.</summary>
  public void Show(ID3D11Texture2D texture, uint slice, (int Width, int Height) size, double captured) {
    Picture? picture;
    lock (queue) {
      if (!free.TryPop(out picture)) return;
    }
    if (picture.Size != size) {
      picture.Dispose();
      picture = CreatePicture(size);
    }
    // Decoded pictures are padded to whole blocks.
    context.CopySubresourceRegion(picture.Texture, 0, 0, 0, 0, texture, slice, new Box(0, 0, 0, size.Width & ~1, size.Height & ~1, 1));
    context.Flush();
    picture.Captured = captured;
    picture.Decoded = Time.Now;
    var period = Refresh.Period;
    lock (queue) queue.Add(picture, picture.Decoded, captured, period);
    arrived.Set();
  }

  /// <summary>The window has another size in pixels.</summary>
  public void Resize(int width, int height) {
    lock (alive) {
      if (stopping) return;
      Interlocked.Exchange(ref windowSize, (long)width << 32 | (uint)height);
      arrived.Set();
    }
  }

  /// <summary>Show text over the picture, or nothing when it is null.</summary>
  /// <param name="place">Each place has one text.</param>
  /// <param name="text">Lines of text, see <see cref="TextImage.Of"/>.</param>
  /// <param name="unit">Display scaling, 1 for 100 %.</param>
  public unsafe void ShowText(TextPlace place, string? text, double unit) {
    lock (alive) {
      if (stopping) return;
      Label? label = null;
      if (text != null) {
        var image = TextImage.Of(text, unit);
        fixed (byte* start = image.Pixels) {
          var texture = Device.CreateTexture2D(
            new Texture2DDescription(Format.B8G8R8A8_UNorm, (uint)image.Width, (uint)image.Height, 1, 1, BindFlags.ShaderResource), new SubresourceData((nint)start, (uint)image.Width * 4));
          label = new(texture, Device.CreateShaderResourceView(texture), image.Width, image.Height, unit);
        }
      }
      // The render thread takes this lock while it holds the device, so nothing here may use the device meanwhile.
      lock (labels) (labels[(int)place], label) = (label, labels[(int)place]);
      label?.Dispose();
      arrived.Set();
    }
  }

  private void Run() {
    uint task = 0;
    Windows.Win32.PInvoke.AvSetMmThreadCharacteristics("Games", ref task);  // runs ahead of ordinary programs
    using var timer = new PreciseTimer();
    using var ready = new EventWaitHandle(false, EventResetMode.AutoReset);
    ready.SafeWaitHandle = new(swapChain.FrameLatencyWaitableObject, true);
    var current = 0L;
    ID3D11RenderTargetView? target = null;
    Picture? last = null;
    var shown = false;
    try {
      while (true) {
        arrived.WaitOne();
        if (stopping) return;
        var direct = Fullscreen;
        if (!shown) ready.WaitOne(100);  // the last picture is on screen, so the next refresh is free
        shown = false;
        // Choose the picture as late as possible, so new ones still make this refresh.
        if (direct) timer.SleepUntil(Refresh.After(Time.Now + DrawTime) - DrawTime);
        using var alone = direct ? new Alone(Graphics) : default;
        Picture? next;
        lock (queue) {
          if (!queue.TryTake(Time.Now, out next)) next = null;
          if (!queue.IsEmpty) arrived.Set();
          if (next != null && last != null) free.Push(last);
        }
        var fresh = next != null;
        last = next ?? last;  // drawn again after a resize or for new text
        var wanted = Interlocked.Read(ref windowSize);
        if (last == null || wanted == 0) continue;
        if (wanted != current || target == null) {
          target?.Dispose();
          swapChain.ResizeBuffers(0, (uint)(wanted >> 32), (uint)wanted, Format.Unknown, SwapChainFlags.FrameLatencyWaitableObject).CheckError();
          using var back = swapChain.GetBuffer<ID3D11Texture2D>(0);
          target = Device.CreateRenderTargetView(back);
          current = wanted;
        }
        Draw(last, target, (int)(wanted >> 32), (int)wanted);
        if (direct) WaitUntilDrawn();
        var result = swapChain.Present(1);
        if (result.Failure) {
          Log.Write($"present failed: {result}");
          return;
        }
        if (direct) {
          shown = ready.WaitOne(100);
          if (fresh && shown) PictureShown?.Invoke(new(last.Captured, last.Decoded, Time.Now));
          presented.Clear();
          continue;
        }
        if (fresh) presented.Enqueue((swapChain.LastPresentCount, last.Captured, last.Decoded));
        ReportShown();
      }
    } finally {
      target?.Dispose();
      last?.Dispose();
    }
  }

  /// <summary>Holds a lock until the end of a block.</summary>
  private readonly ref struct Alone {
    private readonly Lock? held;
    public Alone(Lock gate) => (held = gate).Enter();
    public void Dispose() => held?.Exit();
  }

  private void Draw(Picture picture, ID3D11RenderTargetView target, int width, int height) {
    var place = Fit.Of(picture.Size.Width, picture.Size.Height, width, height);
    // The decoder may use the device in between, so everything is set together.
    using var shared = Device.QueryInterface<ID3D11Multithread>();
    shared.Enter();
    context.ClearRenderTargetView(target, new Color4(0, 0, 0, 1));
    context.OMSetRenderTargets(target);
    context.RSSetViewport((float)place.X, (float)place.Y, (float)place.Width, (float)place.Height);
    context.IASetPrimitiveTopology(PrimitiveTopology.TriangleStrip);
    context.VSSetShader(vertex);
    context.PSSetShader(pixel);
    context.PSSetSampler(0, sampler);
    context.PSSetShaderResources(0, [picture.Luma, picture.Chroma]);
    context.Draw(4, 0);
    context.PSSetShaderResources(0, [null!, null!]);
    lock (labels) {
      for (var i = 0; i < labels.Length; i++) {
        if (labels[i] is not { } label) continue;
        var (x, y) = (TextPlace)i == TextPlace.Corner ? ((int)(16 * label.Unit), (int)(16 * label.Unit)) : ((width - label.Width) / 2, (int)(48 * label.Unit));
        context.RSSetViewport(x, y, label.Width, label.Height);
        context.OMSetBlendState(over);
        context.PSSetShader(textPixel);
        context.PSSetShaderResources(0, [label.View]);
        context.Draw(4, 0);
      }
    }
    context.PSSetShaderResources(0, [null!]);
    context.OMSetBlendState(null);
    shared.Leave();
  }

  /// <summary>Wait for the graphics processor, so that Windows can use the picture at once.</summary>
  private void WaitUntilDrawn() {
    context.End(drawn);
    context.Flush();
    while (!context.IsDataAvailable(drawn, AsyncGetDataFlags.None)) Thread.SpinWait(50);
  }

  /// <summary>Find out when earlier pictures reached the screen.</summary>
  private void ReportShown() {
    if (swapChain.GetFrameStatistics(out var stats).Failure || stats.SyncQPCTime == 0) return;
    var period = Refresh.Period;
    while (presented.TryPeek(out var entry) && (int)(stats.PresentCount - entry.Count) >= 0) {
      presented.Dequeue();
      // The statistics describe the latest refresh; the picture may have come with an earlier one.
      if (entry.Count == stats.PresentCount) {
        var shown = Time.Seconds(stats.SyncQPCTime) - (stats.SyncRefreshCount - stats.PresentRefreshCount) * period;
        PictureShown?.Invoke(new(entry.Captured, entry.Decoded, shown));
      }
    }
  }

  public void Dispose() {
    lock (alive) stopping = true;
    arrived.Set();
    thread.Join();
    lock (queue) {
      queue.Clear();
      foreach (var picture in free) picture.Dispose();
    }
    foreach (var label in labels) label?.Dispose();
    over.Dispose();
    textPixel.Dispose();
    drawn.Dispose();
    sampler.Dispose();
    pixel.Dispose();
    vertex.Dispose();
    swapChain.Dispose();
    context.Dispose();
    Device.Dispose();
    arrived.Dispose();
  }
}
