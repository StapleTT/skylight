// A lock screen for tests. Like that of some desktop shells, it shows empty workspaces while the computer is locked, and
// afterwards goes back to the right ones only on the screens that were there before.
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland

ShellRoot {
    WlSessionLock {
        id: lock
        locked: true
        surface: Component {
            WlSessionLockSurface { color: "#204080" }
        }
    }
    Process {
        running: true
        command: ["sh", "-c", `hyprctl monitors | awk '/^Monitor/ { m = $2 } /active workspace:/ { print m, 2147483647 - $3 }' | while read -r m w; do
            hyprctl dispatch "hl.dsp.focus({monitor=\\"$m\\"})"; hyprctl dispatch "hl.dsp.focus({workspace=$w})"; done`]
    }
    IpcHandler {
        target: "lock"
        function unlock(): void { lock.locked = false; Qt.callLater(Qt.quit); }
    }
}
