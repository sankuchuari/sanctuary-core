import SwiftUI
import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}

@main
struct SanctuaryAdminApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var client = AdminClient()
    @StateObject private var ui = AdminUIState()

    var body: some Scene {
        WindowGroup("Sanctuary 服务端控制台") {
            ContentView()
                .environmentObject(client)
                .environmentObject(ui)
                .frame(minWidth: 1040, minHeight: 680)
        }
        .windowResizability(.contentMinSize)
    }
}
