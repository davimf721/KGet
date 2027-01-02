//
//  UpdateManager.swift
//  KGet
//
//  Updates the app with the kget-bin inside it (src/app_update.rs): the new
//  version is downloaded and checked while the app is open, and put in place
//  once it quits. Nothing is downloaded before the person clicks Update.
//

import AppKit
import SwiftUI

/// Main queue only.
final class UpdateManager: ObservableObject {
    static let shared = UpdateManager()

    enum State: Equatable {
        case idle
        case checking
        case upToDate
        case available(version: String)
        /// From 0 to 1; nil while the size is not known or the file is checked.
        case downloading(version: String, fraction: Double?)
        case ready(version: String)
        case restarting
        /// The first time this version is open, however it was installed.
        case updated(version: String)
        case failed(String)
    }

    @Published private(set) var state: State = .idle
    /// The person chose Later: only About and the KGet menu show the update.
    @Published private(set) var isPutOff = false
    @Published var checksAutomatically: Bool {
        didSet { defaults.set(checksAutomatically, forKey: Keys.automatic) }
    }
    private(set) var releasePage = URL(string: "https://github.com/davimf721/KGet/releases/latest")!

    private enum Keys {
        static let automatic = "checkForUpdatesAutomatically"
        static let lastCheck = "lastUpdateCheck"
        static let updatingTo = "updatingToVersion"
        static let lastOpened = "lastOpenedVersion"
    }

    private let defaults: UserDefaults
    private let currentVersion: String
    /// The version open before this one; "0" is one up to 1.9, which kept no
    /// version, only where its windows were. Nil when KGet is new here.
    private let lastVersion: String?
    /// Only the kget-bin of this very app: one from Homebrew would update
    /// Homebrew's kget. Nil outside an app bundle.
    var binary: () -> URL? = {
        let url = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/kget-bin")
        return FileManager.default.isExecutableFile(atPath: url.path) ? url : nil
    }
    var quit: () -> Void = { NSApp.terminate(nil) }

    /// The person asked for the last check, so its answer always shows.
    private var wasAsked = false
    /// The person already clicked Update, so Retry may download.
    private var wantsUpdate = false
    private var updater: Process?
    private var updaterInput: FileHandle?
    /// Its downloads are stopped for the restart; they go on if it fails.
    private weak var stoppedDownloads: DownloadManager?

    init(defaults: UserDefaults = .standard,
         currentVersion: String = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "") {
        self.defaults = defaults
        self.currentVersion = currentVersion
        // Now: the first window of a new KGet writes its place soon.
        lastVersion = defaults.string(forKey: Keys.lastOpened)
            ?? (defaults.dictionaryRepresentation().keys.contains { $0.hasPrefix("NSWindow Frame") } ? "0" : nil)
        checksAutomatically = defaults.object(forKey: Keys.automatic) as? Bool ?? true
    }

    /// When the app opens: says once that it was updated, or that the last
    /// update did not finish; else looks for a new version at most once a day.
    func appOpened(now: Date = Date()) {
        defaults.set(currentVersion, forKey: Keys.lastOpened)
        if let version = defaults.string(forKey: Keys.updatingTo) {
            defaults.removeObject(forKey: Keys.updatingTo)
            if version != currentVersion {
                state = .failed("KGet could not be updated to \(version). This version still works.")
                return
            }
        }
        if let lastVersion, lastVersion.compare(currentVersion, options: .numeric) == .orderedAscending {
            state = .updated(version: currentVersion)
            return
        }
        let last = defaults.object(forKey: Keys.lastCheck) as? Date ?? .distantPast
        // A date in the future means the clock changed: check.
        guard checksAutomatically, !(0..<86_400).contains(now.timeIntervalSince(last)) else { return }
        check(quietly: true, now: now)
    }

    /// `quietly`: a check nobody asked for does not report "up to date" or a
    /// failure, such as being offline.
    func check(quietly: Bool = false, now: Date = Date()) {
        switch state {
        case .checking:
            // Asked for while the one of the opening runs: that one answers.
            if !quietly { wasAsked = true }
            return
        case .downloading, .restarting: return
        case .ready:
            isPutOff = false
            return
        default: break
        }
        isPutOff = false
        wasAsked = !quietly
        wantsUpdate = false
        state = .checking
        var result: State?
        run(["--check-update", "--jsonl"], onEvent: { [weak self] event in
            switch event.event {
            case "update":
                if let page = event.string("url").flatMap(URL.init(string:)), page.scheme == "https" {
                    self?.releasePage = page
                }
                result = event.bool("newer") == true
                    ? .available(version: event.string("latest") ?? "") : .upToDate
            case "error": result = .failed(event.string("message") ?? Self.unknownError)
            default: break
            }
        }, onExit: { [weak self] in
            guard let self, self.state == .checking else { return }
            let result = result ?? .failed($0 ?? Self.unknownError)
            if case .failed = result {
                self.state = self.wasAsked ? result : .idle
            } else {
                self.defaults.set(now, forKey: Keys.lastCheck)
                self.state = !self.wasAsked && result == .upToDate ? .idle : result
            }
        })
    }

    /// Downloads and checks the new version; the app stays open.
    func update() {
        let version: String
        switch state {
        case .available(let found): version = found
        case .failed: version = ""
        default: return
        }
        isPutOff = false
        wantsUpdate = true
        state = .downloading(version: version, fraction: nil)
        var failure: String?
        run(["update", "--jsonl", "--relaunch", "--wait-pid", "\(ProcessInfo.processInfo.processIdentifier)"],
            isUpdater: true, onEvent: { [weak self] event in
            guard let self, case .downloading(let version, _) = self.state else { return }
            switch event.event {
            case "update":
                self.state = .downloading(version: event.string("latest") ?? version, fraction: nil)
            case "progress":
                self.state = .downloading(version: version, fraction: event.double("percent").map { $0 / 100 })
            case "phase": self.state = .downloading(version: version, fraction: nil)
            case "update_ready": self.state = .ready(version: event.string("version") ?? version)
            case "completed": self.state = .upToDate
            case "error": failure = event.string("message")
            default: break
            }
        }, onExit: { [weak self] in
            guard let self else { return }
            // It ends by itself only before `update_ready`, or if this app
            // did not quit in time.
            switch self.state {
            case .downloading, .ready, .restarting:
                self.defaults.removeObject(forKey: Keys.updatingTo)
                self.state = .failed(failure ?? $0 ?? Self.stopped)
                self.stoppedDownloads?.resumeAfterUpdate(defaults: self.defaults)
                self.stoppedDownloads = nil
            default: break
            }
        })
    }

    /// After a failed check, checks again: nothing is downloaded before a
    /// click on Update.
    func tryAgain() {
        if wantsUpdate { update() } else { check() }
    }

    /// Pauses this app's own downloads, saves them for the new version and
    /// quits; the updater does the rest. The daemon's downloads need nothing.
    func restart(_ downloads: DownloadManager) {
        guard case .ready(let version) = state, let updaterInput else { return }
        state = .restarting
        downloads.stopForUpdate(defaults: defaults) { [weak self] in
            guard let self else { return }
            // The updater may have ended while the downloads were stopping.
            guard self.state == .restarting,
                  (try? updaterInput.write(contentsOf: Data("install\n".utf8))) != nil else {
                downloads.resumeAfterUpdate(defaults: self.defaults)
                self.state = .failed(Self.stopped)
                return
            }
            self.stoppedDownloads = downloads
            self.defaults.set(version, forKey: Keys.updatingTo)
            self.quit()
        }
    }

    func putOff() {
        isPutOff = true
        switch state {
        case .failed, .upToDate, .updated: state = .idle
        default: break
        }
    }

    private static let unknownError = "KGet could not look for updates."
    private static let stopped = "The update stopped. This version still works."

    /// `onExit` gets a message when kget-bin did not start.
    private func run(_ arguments: [String], isUpdater: Bool = false,
                     onEvent: @escaping (KEvent) -> Void, onExit: @escaping (String?) -> Void) {
        guard let binary = binary() else {
            return onExit("KGet's download engine (kget-bin) is missing. Install KGet again.")
        }
        let process = Process(), output = Pipe(), input = Pipe()
        process.executableURL = binary
        process.arguments = arguments
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        process.standardInput = input
        // Writing to an updater that is gone fails instead of killing the app.
        _ = fcntl(input.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        do { try process.run() } catch { return onExit(error.localizedDescription) }
        if isUpdater {
            updater = process
            updaterInput = input.fileHandleForWriting
        } else {
            try? input.fileHandleForWriting.close()
        }
        DispatchQueue.global(qos: .utility).async { [weak self] in
            var buffer = Data()
            while case let chunk = output.fileHandleForReading.availableData, !chunk.isEmpty {
                buffer.append(chunk)
                while let newline = buffer.firstIndex(of: 0x0A) {
                    let line = String(decoding: buffer[buffer.startIndex..<newline], as: UTF8.self)
                    buffer.removeSubrange(buffer.startIndex...newline)
                    if let event = KEvent(line: line) { DispatchQueue.main.async { onEvent(event) } }
                }
            }
            process.waitUntilExit()
            DispatchQueue.main.async {
                if isUpdater, let self, self.updater === process {
                    self.updater = nil
                    self.updaterInput = nil
                }
                onExit(nil)
            }
        }
    }
}

// MARK: - Downloads across the restart

/// What is needed to go on with a download of the app itself after the update.
struct SavedDownload: Codable, Equatable {
    let id: UUID
    /// Without access data: this is written to the app's preferences.
    let url: String
    let hadAccessData: Bool
    let outputPath, fullFilePath: String
    let progress: Double
    let isISO, isTorrent, verifyIntegrity, isAdvanced: Bool
    let expectedSHA256: String?
    /// It was running, so it starts again by itself.
    let wasRunning: Bool
    /// What a paused live stream recorded. Older versions did not save it.
    let recording: Recording?
    /// The engine's form of the link, without secrets.
    let engineURL: String?
    /// `url` lost its secret (`?token=...`), so it does not download.
    let secretRemoved: Bool?
    /// Its kget was running since then when the app ended without quitting,
    /// and may have gone on.
    let runningSince: Date?

    struct Recording: Codable, Equatable {
        let path: String
        let bytes: Int64
    }

    static func withoutAccessData(_ url: String) -> String {
        if UrlPattern.hasBrokenLogin(url) { return UrlPattern.shown(url) }
        // FTP and SFTP keep the user name, which SSH keys need; it may have an "@".
        let named = url.range(of: "^s?ftp://", options: [.regularExpression, .caseInsensitive]) != nil
        return url.replacingOccurrences(of: named ? "^([^:/?#]+://[^/?#:]*):[^/?#]*(@)" : "^([^:/?#]+://)[^/?#]*@()",
                                        with: "$1$2", options: .regularExpression)
    }
}

extension DownloadManager {
    private static let savedKey = "downloadsToResumeAfterUpdate"

    /// Not those on their way to the queue.
    var ownUnfinished: [Download] {
        downloads.filter { $0.queueJobId == nil && $0.isInFlight && unconfirmed[$0.id] == nil }
    }

    func hasAccessData(_ download: Download) -> Bool {
        download.withoutLinkSecret != nil || SavedDownload.withoutAccessData(download.url) != download.url
    }

    /// Downloads the restart interrupts; the daemon's are not among them.
    var interruptedByRestart: Int { ownUnfinished.filter { $0.status != .paused }.count }

    /// Saves the app's unfinished downloads, stops them as Pause does, and
    /// calls `done` when their processes are gone.
    func stopForUpdate(defaults: UserDefaults = .standard, done: @escaping () -> Void) {
        stopOwn(goOnLater: true, defaults: defaults, done: done)
    }

    /// With `goOnLater` false they come back paused.
    func stopOwn(goOnLater: Bool, defaults: UserDefaults = .standard, done: @escaping () -> Void) {
        // From here on all are paused, also those that go on by themselves.
        keepsPausedIn = nil
        let unfinished = Set(ownUnfinished.map(\.id))
        let saved = downloads.filter { unfinished.contains($0.id) || $0.asksForLink }
            .map { Self.saved($0, wasRunning: goOnLater && $0.isInFlight && $0.status != .paused) }
        if let data = try? JSONEncoder().encode(saved), !saved.isEmpty {
            defaults.set(data, forKey: Self.savedKey)
        }
        interruptAll(done: done)
    }

    private static func saved(_ row: Download, wasRunning: Bool, runningSince: Date? = nil) -> SavedDownload {
        var download = row
        var recording: SavedDownload.Recording?
        if row.status == .paused, row.isRecording {
            recording = .init(path: row.fullFilePath, bytes: (row.savedFile?["bytes"] as? NSNumber)?.int64Value ?? 0)
        }
        download.forgetSavedFile() // when it goes on, it records another
        let secretless = row.withoutLinkSecret
        let url = secretless ?? SavedDownload.withoutAccessData(download.url)
        return SavedDownload(
            id: download.id, url: url, hadAccessData: row.asksForLink || secretless != nil || url != download.url,
            outputPath: download.outputPath, fullFilePath: download.fullFilePath,
            progress: download.progress, isISO: download.isISO, isTorrent: download.isTorrent,
            verifyIntegrity: download.verifyIntegrity, isAdvanced: download.isAdvanced,
            expectedSHA256: download.expectedSHA256, wasRunning: wasRunning, recording: recording,
            engineURL: row.engineURL, secretRemoved: secretless != nil, runningSince: runningSince ?? row.leftRunningSince)
    }

    /// Saves the paused downloads, and those that run, when they change, in
    /// case the app ends without quitting. All come back paused: the kget of a
    /// running one goes on after a crash, and the engine refuses a second one
    /// on its file. Not for videos and torrents, which it does not refuse.
    /// Called for every event: the progress of a running one is not followed.
    func keepPaused(_ rows: [Download]) {
        guard let defaults = keepsPausedIn else { return }
        let known = Dictionary(keptPaused.map { ($0.id, $0) }, uniquingKeysWith: { $1 })
        let paused = rows.compactMap { row -> SavedDownload? in
            guard row.queueJobId == nil, unconfirmed[row.id] == nil else { return nil }
            if row.status == .paused || row.asksForLink, !hasProcess(row.id) { return Self.saved(row, wasRunning: false) }
            // Until `started`, neither its kind nor the secrets of its link are known.
            guard row.isInFlight, !row.isVideo, !row.isTorrent, row.engineURL != nil else { return nil }
            var steady = row
            let since = known[row.id]?.runningSince
            if since != nil, let progress = known[row.id]?.progress { steady.progress = progress }
            return Self.saved(steady, wasRunning: false, runningSince: since ?? Date())
        }
        guard paused != keptPaused else { return }
        keptPaused = paused
        if paused.isEmpty {
            defaults.removeObject(forKey: Self.savedKey)
        } else if let data = try? JSONEncoder().encode(paused) {
            defaults.set(data, forKey: Self.savedKey)
        }
    }

    /// Whether the kget left running since then completed this file: it is
    /// there, newer than that, without a `.part`. An older file of that name
    /// does not count. Times may be in steps of 2 s on external disks.
    static func wasFinished(_ path: String, since: Date) -> Bool {
        var info = stat()
        guard stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG,
              !FileManager.default.fileExists(atPath: path + ".part") else { return false }
        return Double(info.st_ctimespec.tv_sec) + 2 >= since.timeIntervalSince1970
    }

    /// A download left running that ended meanwhile: to download it again
    /// would replace the complete file. Says so, and starts nothing.
    func endedMeanwhile(_ download: Download) -> Bool {
        guard let index = downloads.firstIndex(where: { $0.id == download.id }),
              let since = downloads[index].leftRunningSince, downloads[index].status != .completed,
              Self.wasFinished(downloads[index].fullFilePath, since: since) else { return false }
        downloads[index].status = .failed
        downloads[index].error = "“\(download.filename)” is already in the folder, and was not downloaded again. "
            + "To replace it, add the link again."
        return true
    }

    /// Brings back what `stopOwn` or `keepPaused` saved, once.
    func resumeAfterUpdate(defaults: UserDefaults = .standard) {
        defer {
            (keepsPausedIn, keptPaused) = (defaults, [])
            keepPaused(downloads)
        }
        guard let data = defaults.data(forKey: Self.savedKey) else { return }
        defaults.removeObject(forKey: Self.savedKey)
        guard let saved = try? JSONDecoder().decode([SavedDownload].self, from: data) else { return }
        var whole: Set<UUID> = []
        for item in saved.reversed() {
            if let since = item.runningSince, Self.wasFinished(item.fullFilePath, since: since) { continue }
            // Still in the list when the update stopped before the app quit.
            if let download = downloads.first(where: { $0.id == item.id }) {
                if item.wasRunning { resumeDownload(download) }
                continue
            }
            var download = Download(
                id: item.id, url: item.url, outputPath: item.outputPath, fullFilePath: item.fullFilePath,
                status: .paused, progress: item.progress, speed: "", eta: "", isISO: item.isISO,
                isTorrent: item.isTorrent, verifyIntegrity: item.verifyIntegrity,
                expectedSHA256: item.expectedSHA256, isAdvanced: item.isAdvanced)
            download.engineURL = item.engineURL
            download.leftRunningSince = item.runningSince
            download.linkSecretRemoved = item.secretRemoved == true // Resume and Retry ask for the link
            if !download.linkSecretRemoved, download.withoutLinkSecret != nil {
                download.keepsWholeLink = true
                whole.insert(download.id)
            }
            if let recording = item.recording, !item.hadAccessData || download.linkSecretRemoved {
                download.showRecording(path: recording.path, bytes: recording.bytes)
            } else if item.hadAccessData {
                download.status = .failed
                download.cameBackCut = true
                download.error = download.linkSecretRemoved
                    ? "For your safety, this link was saved without the part that may hold a secret. Add the link again."
                    : "KGet does not keep sign-in details. Add the link again."
            }
            downloads.insert(download, at: 0)
            if item.wasRunning && !item.hadAccessData { resumeDownload(download) }
        }
        guard !whole.isEmpty else { return }
        whenOldLinksMayBeCleaned { [weak self] in
            guard let self else { return }
            for index in self.downloads.indices where whole.contains(self.downloads[index].id) {
                self.downloads[index].keepsWholeLink = false
            }
        }
    }
}

// MARK: - Views

/// The update, in the window and the menu bar panel.
struct UpdateNotice: View {
    @EnvironmentObject var updates: UpdateManager

    var body: some View {
        if !updates.isPutOff, let text = updates.noticeText {
            HStack(spacing: 10) {
                Image(systemName: "arrow.down.app.fill").foregroundStyle(Color.accentColor)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 6) {
                    Text(text)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                    // Two rows when one does not fit (menu bar panel).
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { UpdateActions(offersLater: true) }
                        VStack(alignment: .leading, spacing: 6) { UpdateActions(offersLater: true) }
                    }
                }
                Spacer(minLength: 0)
            }
            .controlSize(.small)
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            .background(Color.accentColor.opacity(0.07))
            .overlay(alignment: .bottom) { Divider().opacity(0.35) }
        }
    }
}

extension UpdateManager {
    /// Whether the notice shows with this problem of the queue. Only news that
    /// nobody asked for waits, and only for a queue that does not work or an
    /// error: an old queue may stay for weeks.
    func showsNotice(with problem: QueueProblem?) -> Bool {
        switch problem {
        case nil, .old, .noTorrent: return true
        case .unavailable, .error: break
        }
        switch state {
        case .idle, .checking, .upToDate, .available, .updated: return wasAsked
        case .downloading, .ready, .restarting, .failed: return true
        }
    }

    /// What the notice says; nil when there is nothing to show.
    var noticeText: String? {
        switch state {
        case .idle, .checking: return nil
        case .upToDate: return "KGet is up to date."
        case .available(let version): return "KGet \(version) is available."
        case .downloading(let version, _):
            return version.isEmpty ? "Downloading the update…" : "Downloading KGet \(version)…"
        case .ready(let version): return "KGet \(version) is ready to install."
        case .restarting: return "Pausing downloads and restarting…"
        case .updated(let version): return "KGet was updated to \(version)."
        case .failed(let message): return message
        }
    }
}

/// The buttons for the current state.
struct UpdateActions: View {
    @EnvironmentObject var updates: UpdateManager
    @EnvironmentObject var downloadManager: DownloadManager
    let offersLater: Bool
    @State private var asksToRestart = false

    var body: some View {
        switch updates.state {
        case .idle, .checking:
            Button("Check for Updates…") { updates.check() }.disabled(updates.state == .checking)
        case .upToDate:
            if offersLater { Button("OK") { updates.putOff() } } else { check }
        case .available:
            Button("Update") { updates.update() }.buttonStyle(.borderedProminent)
            Link("What's New", destination: updates.releasePage)
            later
        case .downloading(_, let fraction):
            ProgressView(value: fraction).frame(width: 160)
        case .ready:
            Button("Restart to Update") {
                if downloadManager.interruptedByRestart > 0 { asksToRestart = true } else {
                    updates.restart(downloadManager)
                }
            }
            .buttonStyle(.borderedProminent)
            .confirmationDialog("Restart KGet now?", isPresented: $asksToRestart) {
                Button("Pause and Restart") { updates.restart(downloadManager) }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Active downloads pause and continue after KGet restarts."
                    + QuitAlerts.notKept(downloadManager.ownUnfinished.filter(downloadManager.hasAccessData).count))
            }
            later
        case .restarting:
            ProgressView()
        case .updated(let version):
            Link("What's New", destination: URL(string: "https://github.com/davimf721/KGet/releases/tag/v\(version)")
                ?? updates.releasePage)
            if offersLater { Button("OK") { updates.putOff() } } else { check }
        case .failed:
            Button("Retry") { updates.tryAgain() }
            Link("Open Release Page", destination: updates.releasePage)
            later
        }
    }

    private var check: some View { Button("Check for Updates…") { updates.check() } }

    @ViewBuilder private var later: some View {
        if offersLater { Button("Later") { updates.putOff() } }
    }
}
