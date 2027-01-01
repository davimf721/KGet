//
//  QueueService.swift
//  KGet
//
//  The daemon behind the download queue: whether it runs, its version, who
//  started it, and restarting it from the app.
//

import SwiftUI

/// The daemon the app is connected to.
struct QueueDaemon: Equatable {
    let version: String
    /// Its pid and start time, which tell it from any other.
    let process: String
}

enum QueueProblem: Equatable {
    case unavailable(String)
    case error(String)
    case old(version: String)
    case noTorrent
}

extension DownloadManager {
    private static let startedKey = "startedQueueDaemon"

    /// Empty outside the app itself (tests), where no version is compared.
    static let bundleVersion: String = {
        guard Bundle.main.bundleIdentifier?.hasPrefix("com.davimf721.kget") == true else { return "" }
        return Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    }()

    func queueWasStarted(_ process: String) {
        UserDefaults.standard.set(process, forKey: Self.startedKey)
    }

    /// Whether this app, now or when it was open before, started the daemon.
    var startedQueueDaemon: Bool {
        guard let daemon = queueDaemon else { return false }
        return UserDefaults.standard.string(forKey: Self.startedKey) == daemon.process
    }

    /// After an update of the app, the daemon goes on with the old version.
    var queueIsOld: Bool {
        guard let daemon = queueDaemon, !daemon.version.isEmpty, !appVersion.isEmpty else { return false }
        return daemon.version.compare(appVersion, options: .numeric) == .orderedAscending
    }

    /// What the notice says. First why a file stayed: nothing else says it,
    /// and it is true with or without the queue. It waits for an error, which
    /// answers what the person just did. Then an error: the others last until
    /// a restart, and would hide that it failed.
    var queueProblem: QueueProblem? {
        if let fileNotice { return .error(queueError ?? fileNotice) }
        if case .unavailable(let message) = queueState { return .unavailable(message) }
        if let queueError { return .error(queueError) }
        if queueIsOld, !restartingQueue { return .old(version: queueDaemon?.version ?? "") }
        return queueLacksTorrent ? .noTorrent : nil
    }

    /// Takes away the error that shows; the one behind it was not read yet.
    func dismissNotice() {
        if queueError != nil { queueError = nil } else { fileNotice = nil }
    }

    var queueStatus: String {
        if restartingQueue { return "Restarting…" }
        switch queueState {
        case .connecting: return "Starting…"
        case .connected: return "Running"
        case .off: return "Stopped"
        case .unavailable: return queue.isStuck ? "Not available" : "Stopped"
        }
    }

    /// The version and who started it; nil if it does not run.
    var queueDetails: String? {
        guard !restartingQueue, let daemon = queueDaemon else { return nil }
        var text = daemon.version.isEmpty ? "Version not known" : "Version \(daemon.version)"
        if !daemon.version.isEmpty, !appVersion.isEmpty, daemon.version != appVersion { text += " (KGet is \(appVersion))" }
        return text + (startedQueueDaemon ? "" : ", started by another program")
    }

    /// The jobs of a daemon that just answered are in the list.
    func queueAnswered() {
        if let old = restartedFrom {
            restartedFrom = nil
            if queueDaemon?.process == old {
                queueError = "The download queue did not stop, so it was not restarted. Try again in a moment."
                return
            }
        }
        // Once: what it starts may be old too, such as a kget from Homebrew.
        guard queueIsOld, startedQueueDaemon, !restartedOldQueue, activeInQueue.isEmpty else { return }
        restartedOldQueue = true
        restartQueue(useFolder: false)
    }

    /// Restarts the queue for the person, who decides first if it is not the
    /// app's own.
    func askToRestartQueue(useFolder: Bool = false) {
        guard !restartingQueue else { return }
        if queueDaemon != nil, !startedQueueDaemon, !confirmQueueRestart() { return }
        queueError = nil
        restartQueue(useFolder: useFolder)
    }

    static func confirmRestart() -> Bool {
        let alert = NSAlert()
        alert.messageText = "Restart a download queue that KGet did not start?"
        alert.informativeText = "Another program started it, such as Terminal or the browser extension. "
            + "Its downloads pause and then go on, but options given when it was started, such as access over HTTP, are lost."
        alert.addButton(withTitle: "Restart Queue")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate(ignoringOtherApps: true) // it may run only in the menu bar
        return alert.runModal() == .alertFirstButtonReturn
    }
}

// MARK: - Views

struct RestartQueueButton: View {
    @EnvironmentObject var downloadManager: DownloadManager
    var useFolder = false

    var body: some View {
        Button(downloadManager.restartingQueue ? "Restarting…" : "Restart Queue") {
            downloadManager.askToRestartQueue(useFolder: useFolder)
        }
        .disabled(downloadManager.restartingQueue)
        .help("Downloads in the queue pause and then go on.")
    }
}

/// Restart Queue, or Start Queue when it does not run.
struct QueueServiceButton: View {
    @EnvironmentObject var downloadManager: DownloadManager

    var body: some View {
        if downloadManager.restartingQueue || downloadManager.queueState == .connected {
            RestartQueueButton()
        } else {
            Button("Start Queue") { downloadManager.startQueue() }
                .disabled(downloadManager.queueState == .connecting)
        }
    }
}

/// The line in the menu bar panel.
struct QueueServiceRow: View {
    @EnvironmentObject var downloadManager: DownloadManager

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 1) {
                Text("Download queue: \(downloadManager.queueStatus)").font(.system(size: 11, weight: .medium))
                if let details = downloadManager.queueDetails {
                    Text(details).font(.system(size: 10)).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            QueueServiceButton().buttonStyle(GlassButtonStyle())
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
    }
}
