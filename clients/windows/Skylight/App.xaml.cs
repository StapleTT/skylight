using Microsoft.UI.Xaml;
using Skylight.Core;

namespace Skylight;

public partial class App : Application {
  private HomeWindow? home;

  /// <summary>Whether this is a test run, which must leave the user's things alone.</summary>
#if TESTING
  public static bool Testing { get; } = Environment.GetCommandLineArgs().Any(argument => argument.StartsWith("--test"));
#else
  public static bool Testing => false;
#endif

  public App() => InitializeComponent();

  protected override void OnLaunched(LaunchActivatedEventArgs args) {
    UnhandledException += (_, e) => Log.Write($"crash: {e.Exception}");
    AppDomain.CurrentDomain.UnhandledException += (_, e) => Log.Write($"crash: {e.ExceptionObject}");
#if TESTING
    if (Environment.GetCommandLineArgs() is [_, "--test", var address, var seconds, ..]) {
      _ = TestAsync(HostAddress.Parse(address)!, int.Parse(seconds));
      return;
    }
#endif
    DispatcherShutdownMode = DispatcherShutdownMode.OnExplicitShutdown;  // a stream may outlast the home page
    home = new HomeWindow();
    home.Activate();
#if TESTING
    if (Environment.GetCommandLineArgs() is [_, "--test-home", var folder, ..]) _ = home.TestAsync(folder);
#endif
  }

  /// <summary>The user started skylight again.</summary>
  public void ShowHome() => home?.DispatcherQueue.TryEnqueue(home.BringBack);

#if TESTING
  /// <summary>Pair with a host, stream for some seconds and quit. With <c>--stress</c> it streams several times and changes the texts all the time.</summary>
  private async Task TestAsync(HostAddress address, int seconds) {
    try {
      var paired = await PairingClient.PairAsync(address, code => Log.Write($"test: code {code.Check}{code.Proof}"), default);
      for (var round = Environment.GetCommandLineArgs().Contains("--stress") ? 5 : 1; round > 0; round--) {
        var stream = new StreamController("test", address, paired.Fingerprint, paired.Token, 0, new() { Statistics = Environment.GetCommandLineArgs().Contains("--statistics") });
        _ = Task.Delay(seconds * 1000).ContinueWith(_ => stream.Close());
        Log.Write($"test: ended {await stream.RunAsync()}, {round - 1} to go");
        GC.Collect();
        GC.WaitForPendingFinalizers();
      }
    } catch (Exception e) {
      Log.Write($"test: {e}");
    }
    Exit();
  }
#endif
}
