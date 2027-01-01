//
//  KGetApp.swift
//  KGet - Modern Download Manager
//
//  Native macOS wrapper for the Rust KGet binary
//

import SwiftUI
import UserNotifications

@main
struct KGetApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var appDelegate
    @StateObject private var downloadManager = DownloadManager.shared
    @StateObject private var updates = UpdateManager.shared
    
    var body: some Scene {
        WindowGroup {
            ContentView()
                .environmentObject(downloadManager)
                .environmentObject(updates)
                .onOpenURL { url in
                    handleURL(url)
                }
                // A link goes to the window already open, instead of making a
                // new one each time; with none open, SwiftUI still makes one
                // (KGE-113).
                .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
        }
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Check for Updates…") { updates.check() }
            }
            CommandGroup(replacing: .newItem) {
                Button("New Download…") {
                    downloadManager.showNewDownloadSheet = true
                }
                .keyboardShortcut("n", modifiers: .command)
            }
        }
        
        // Menu Bar Extra (always visible in menu bar)
        // The number of running downloads stays next to the icon, also with
        // the window closed.
        MenuBarExtra {
            MenuBarView()
                .environmentObject(downloadManager)
                .environmentObject(updates)
        } label: {
            let running = downloadManager.runningCount
            HStack {
                Image(systemName: "arrow.down.circle.fill")
                if running > 0 { Text("\(running)") }
            }
            .accessibilityLabel(running == 0 ? "KGet" : "KGet, \(running) running")
        }
        .menuBarExtraStyle(.window)
        
        Settings {
            SettingsView()
                .environmentObject(downloadManager)
                .environmentObject(updates)
        }
    }
    
    /// Links from outside the app only fill in the New Download sheet.
    private func handleURL(_ url: URL) {
        downloadManager.offerLink(url)
    }
}

// MARK: - App Delegate
class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    
    func applicationDidFinishLaunching(_ notification: Notification) {
        // Request notification permissions
        UNUserNotificationCenter.current().delegate = self
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { granted, error in
            if granted {
                print("Notification permission granted")
            }
        }
        
        DownloadManager.shared.startQueue()
        DownloadManager.shared.resumeAfterUpdate()
        UpdateManager.shared.appOpened()

        // Register for Services menu
        NSApp.servicesProvider = ServiceProvider.shared
        NSUpdateDynamicServices()
    }
    
    private var isQuitting = false

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        // The restart for an update was already confirmed, and a question
        // would hold back a logout or shutdown, which have a reason here.
        let reason = NSAppleEventManager.shared().currentAppleEvent?.attributeDescriptor(forKeyword: kAEQuitReason)
        let isUpdate = UpdateManager.shared.state == .restarting // it stopped them already
        if isUpdate || reason != nil {
            return DownloadManager.shared.queueAtQuit(stopsOwn: !isUpdate) { sender.reply(toApplicationShouldTerminate: true) }
        }
        // Quit chosen again, in the Dock, with the question open.
        if isQuitting { return .terminateCancel }
        isQuitting = true
        defer { isQuitting = false }
        return DownloadManager.shared.quit(asking: QuitAlerts()) ? .terminateNow : .terminateCancel
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        return false // Keep running in menu bar
    }
    
    // No application(_:open:) here: with it, SwiftUI hands the links to the
    // delegate instead of the window group's onOpenURL, which also opens the
    // window when the app runs only in the menu bar (KGE-108).

    // Handle notifications when app is in foreground
    func userNotificationCenter(_ center: UNUserNotificationCenter, 
                                willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .sound])
    }
}

// MARK: - Services Provider (for macOS Services menu)
class ServiceProvider: NSObject {
    static let shared = ServiceProvider()
    
    @objc func downloadURL(_ pboard: NSPasteboard, userData: String, error: AutoreleasingUnsafeMutablePointer<NSString?>) {
        guard let items = pboard.pasteboardItems else { return }
        
        for item in items {
            if let urlString = item.string(forType: .URL) ?? item.string(forType: .string) {
                DownloadManager.shared.startOrList(urlString)
            }
        }
    }
}
