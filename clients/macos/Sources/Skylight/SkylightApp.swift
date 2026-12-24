import SkylightCore
import SwiftUI

@main
struct SkylightApp: App {
  @NSApplicationDelegateAdaptor private var delegate: AppDelegate

  var body: some Scene {
    Window("skylight", id: "home") { HomeView() }
      .defaultSize(width: 760, height: 500)
      .windowResizability(.contentMinSize)
      .commands {
        CommandMenu("Stream") {
          Button("Disconnect") { StreamController.active?.close() }
            .keyboardShortcut("q", modifiers: [.control, .option, .shift])
        }
      }
    Settings { SettingsView() }
  }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
  func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { true }

  /// Quitting during a stream disconnects first.
  func applicationShouldTerminate(_ app: NSApplication) -> NSApplication.TerminateReply {
    guard let stream = StreamController.active else { return .terminateNow }
    stream.close {
      // The main queue may be on hold while AppKit waits for the reply.
      RunLoop.main.perform(inModes: [.common, .modalPanel]) { app.reply(toApplicationShouldTerminate: true) }
      CFRunLoopWakeUp(CFRunLoopGetMain())
    }
    return .terminateLater
  }
}
