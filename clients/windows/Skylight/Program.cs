using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace Skylight;

internal static class Program {
  [STAThread]
  private static void Main(string[] args) {
#if TESTING
    if (args is ["--self-test", var file]) {
      SelfTest.Run(file);
      return;
    }
#endif
    WinRT.ComWrappersSupport.InitializeComWrappers();
    // Starting skylight again shows the page that is open already.
    var first = AppInstance.FindOrRegisterForKey(App.Testing ? "test" : "skylight");
    if (!first.IsCurrent) {
      Task.Run(async () => await first.RedirectActivationToAsync(AppInstance.GetCurrent().GetActivatedEventArgs())).Wait();
      return;
    }
    first.Activated += (_, _) => (Application.Current as App)?.ShowHome();
    Application.Start(start => {
      SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
      _ = new App();
    });
  }
}
