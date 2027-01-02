//
//  DownloadManager.swift
//  KGet
//
//  Manages downloads by interfacing with the Rust kget binary
//

import Foundation
import Combine
import UserNotifications
import CommonCrypto
import AppKit
import SwiftUI

// MARK: - Constants

private enum Constants {
    static let sha256ChunkSize = 1024 * 1024  // 1MB
    static let progressUIUpdateInterval: TimeInterval = 0.1
}

// MARK: - JSONL Events

/// One line of `kget --jsonl` output (protocol version 1).
struct KEvent {
    let event: String
    let raw: [String: Any]

    init(event: String, raw: [String: Any]) {
        self.event = event
        self.raw = raw
    }

    init?(line: String) {
        guard let data = line.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let event = obj["event"] as? String
        else { return nil }
        self.event = event
        self.raw = obj
    }

    func string(_ key: String) -> String? { raw[key] as? String }
    func double(_ key: String) -> Double? { (raw[key] as? NSNumber)?.doubleValue }
    func int64(_ key: String) -> Int64? { (raw[key] as? NSNumber)?.int64Value }
    func bool(_ key: String) -> Bool? { (raw[key] as? NSNumber)?.boolValue }
    func array(_ key: String) -> [[String: Any]] { raw[key] as? [[String: Any]] ?? [] }
}

// MARK: - Formatters

struct Formatters {
    /// 1 KB is 1024 bytes, as in the speeds and the speed limit.
    static func formatBytes(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .binary)
    }
    
    static func formatSpeed(_ bytesPerSecond: Double) -> String {
        switch bytesPerSecond {
        case ..<1024:
            return String(format: "%.0f B/s", bytesPerSecond)
        case ..<(1024 * 1024):
            return String(format: "%.1f KB/s", bytesPerSecond / 1024)
        default:
            return String(format: "%.2f MB/s", bytesPerSecond / 1024 / 1024)
        }
    }
    
    static func formatTime(_ seconds: Double) -> String {
        switch seconds {
        case ..<60:
            return String(format: "%.0fs", seconds)
        case ..<3600:
            return String(format: "%dm %ds", Int(seconds) / 60, Int(seconds) % 60)
        default:
            return String(format: "%dh %dm", Int(seconds) / 3600, (Int(seconds) % 3600) / 60)
        }
    }
}

// MARK: - Filename Extractor

struct FilenameExtractor {
    static func extract(from urlString: String) -> String {
        urlString.hasPrefix("magnet:") ? extractFromMagnet(urlString) : extractFromURL(urlString)
    }
    
    private static func extractFromMagnet(_ magnet: String) -> String {
        guard let range = magnet.range(of: "dn=") else {
            return "Torrent_\(Int(Date().timeIntervalSince1970))"
        }
        let afterDn = magnet[range.upperBound...]
        let name = afterDn.range(of: "&").map { String(afterDn[..<$0.lowerBound]) } ?? String(afterDn)
        return name.removingPercentEncoding ?? name
    }
    
    private static func extractFromURL(_ urlString: String) -> String {
        guard let url = URL(string: urlString) else { return defaultFilename() }
        let filename = url.lastPathComponent
        return filename.isEmpty || filename == "/" ? defaultFilename() : filename
    }
    
    private static func defaultFilename() -> String {
        "download_\(Int(Date().timeIntervalSince1970))"
    }
}

// MARK: - Input Validation

struct DownloadValidator {
    static func isSupportedMagnet(_ value: String) -> Bool {
        guard value.lowercased().hasPrefix("magnet:?") else { return false }
        let hexPattern = #"(?i)xt=urn:btih:[a-f0-9]{40}($|&)"#
        let base32Pattern = #"(?i)xt=urn:btih:[a-z2-7]{32}($|&)"#
        let btmhPattern = #"(?i)xt=urn:btmh:[a-z0-9]+($|&)"#
        return value.range(of: hexPattern, options: .regularExpression) != nil
            || value.range(of: base32Pattern, options: .regularExpression) != nil
            || value.range(of: btmhPattern, options: .regularExpression) != nil
    }

    static func validate(_ value: String) -> String? {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "Enter a URL or magnet link." }
        // kget-bin would read it as an option (it also gets the link after
        // "--", see buildArguments).
        guard !trimmed.hasPrefix("-") else { return "A link cannot start with \"-\"." }
        if trimmed.lowercased().hasPrefix("magnet:") && !isSupportedMagnet(trimmed) {
            return "Invalid magnet link. Expected a btih/btmh info hash."
        }
        let lower = trimmed.lowercased()
        guard lower.hasPrefix("http://")
            || lower.hasPrefix("https://")
            || lower.hasPrefix("ftp://")
            || lower.hasPrefix("sftp://")
            || lower.hasPrefix("webdav://")
            || lower.hasPrefix("webdavs://")
            || lower.hasPrefix("magnet:?")
            || isTorrentFile(trimmed)
        else {
            return "Supported: http, https, ftp, sftp, webdav, magnet links and .torrent files."
        }
        return nil
    }

    static func normalize(_ value: String) -> String {
        value.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Local `.torrent` path or `http(s)://…/x.torrent` URL.
    static func isTorrentFile(_ value: String) -> Bool {
        let lower = value.lowercased()
        let path = lower.split(separator: "?").first.map(String.init) ?? lower
        return path.hasSuffix(".torrent")
    }
}

// MARK: - SHA256 Calculator

private class SHA256Calculator {
    private let filePath: String
    private let fileSize: Int64
    private let onProgress: (Double) -> Void
    
    init(filePath: String, fileSize: Int64, onProgress: @escaping (Double) -> Void) {
        self.filePath = filePath
        self.fileSize = fileSize
        self.onProgress = onProgress
    }
    
    func calculate() -> String? {
        guard let fileHandle = FileHandle(forReadingAtPath: filePath) else { return nil }
        defer { try? fileHandle.close() }
        
        var context = CC_SHA256_CTX()
        CC_SHA256_Init(&context)
        
        var bytesRead: Int64 = 0
        var lastProgressUpdate = Date()
        
        while true {
            let data = fileHandle.readData(ofLength: Constants.sha256ChunkSize)
            guard !data.isEmpty else { break }
            
            data.withUnsafeBytes { _ = CC_SHA256_Update(&context, $0.baseAddress, CC_LONG(data.count)) }
            bytesRead += Int64(data.count)
            
            let now = Date()
            if now.timeIntervalSince(lastProgressUpdate) >= Constants.progressUIUpdateInterval {
                onProgress(fileSize > 0 ? Double(bytesRead) / Double(fileSize) * 100 : 0)
                lastProgressUpdate = now
            }
            
            if bytesRead >= fileSize { break }
        }
        
        var digest = [UInt8](repeating: 0, count: Int(CC_SHA256_DIGEST_LENGTH))
        CC_SHA256_Final(&digest, &context)
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}

// MARK: - Binary Locator

private struct BinaryLocator {
    static func findKgetBinary() -> String? {
        let paths: [String?] = [
            Bundle.main.executableURL?.deletingLastPathComponent().appendingPathComponent("kget-bin").path,
            "/opt/homebrew/bin/kget",          // Homebrew on Apple Silicon
            "/usr/local/bin/kget",             // Homebrew on Intel
            NSHomeDirectory() + "/.cargo/bin/kget",
        ]
        return paths.compactMap { $0 }.first { FileManager.default.isExecutableFile(atPath: $0) }
    }
}

// MARK: - Supporting Types

private struct DownloadConfiguration {
    let url: String
    let outputPath: String
    let advanced: Bool
    let verifyISO: Bool
    let verifyISOIntegrity: Bool
    let expectedSHA256: String?
    
    var isTorrent: Bool { url.lowercased().hasPrefix("magnet:") || DownloadValidator.isTorrentFile(url) }
    var effectiveAdvanced: Bool { advanced && !isTorrent }
    var shouldVerify: Bool { verifyISO || (verifyISOIntegrity && url.lowercased().hasSuffix(".iso")) }
}

// MARK: - Download Manager

/// All mutable state (`downloads`, `processes`, buffers) is only touched on the
/// main queue; process callbacks hop to it with `DispatchQueue.main.async`.
class DownloadManager: ObservableObject {
    static let shared = DownloadManager()
    
    @Published var downloads: [Download] = []
    @Published var showNewDownloadSheet = false
    /// A link that came from outside the app (a kget:// link, a magnet link,
    /// a file opened in Finder), waiting in the New Download sheet. It never
    /// starts on its own: any web page can open a kget:// link.
    @Published var incomingLink: String?
    @Published var isMenuBarOnly = false
    @Published var defaultDownloadPath: URL
    @Published var verifyISOIntegrity = true
    @Published var selectedDownloadId: UUID?
    @Published var lastStartError: String?
    @Published var showNotifications = true
    @Published var useAdvancedByDefault = false
    @Published var speedLimitKBPerSecond = ""
    @Published var autoExtract = false
    @Published var videoQuality = "best"
    @Published var ytdlpPath = ""
    /// Send the address of the file's own site as `Referer`.
    @Published var autoReferer = true
    @Published var hideLinkSecrets = true {
        didSet {
            LinkSecrets.areHidden = hideLinkSecrets
            if hideLinkSecrets, !oldValue { cleanSavedLinks() }
        }
    }
    /// Waits for the engine to save that they are hidden.
    @Published var isHidingLinkSecrets = false
    /// Links cleaned that the person was not told about.
    @Published var cleanedLinks = 0
    /// The file that needs its link again (see LinkSecrets.swift).
    @Published var needsLinkFor: String?
    @Published var historyEntries: [HistoryEntry] = []
    @Published var clipboardDetectedURL: String?
    @Published var diagnostics = ""
    /// The daemon's queue (DaemonQueue.swift). Its jobs are in `downloads`,
    /// with a `queueJobId`.
    @Published var queueState = DaemonQueue.State.off
    /// Why the last action on a queue job failed.
    @Published var queueError: String?
    @Published var fileNotice: String?   // why the file of a removed download stayed
    let queue = DaemonQueue()
    /// Jobs to remove once they stop, and whether to delete their file too.
    var queueRemovals: [UInt64: Bool] = [:]
    /// Jobs whose `repeat` has no answer yet.
    var repeatingJobs: Set<UInt64> = []
    /// New downloads on their way to the daemon (QueueDownloads.swift).
    var unconfirmed: [UUID: UnconfirmedDownload] = [:]
    /// Jobs seen while answers were on their way (QueueDownloads.swift).
    var unknownJobs: Set<UInt64> = []
    /// A torrent runs in the app because this daemon cannot download it.
    @Published var queueLacksTorrent = false
    /// State changes seen per job, to notice an answer older than them.
    var queueRevisions: [UInt64: Int] = [:]

    /// Settings the daemon shares (SharedSettings.swift) that it does not use,
    /// and why.
    @Published var settingNotices: [SharedSetting: SettingNotice] = [:]
    @Published var restartingQueue = false

    /// The daemon that answers now (QueueService.swift).
    @Published var queueDaemon: QueueDaemon?
    var appVersion = DownloadManager.bundleVersion
    var confirmQueueRestart: () -> Bool = DownloadManager.confirmRestart
    /// The daemon a restart was to stop.
    var restartedFrom: String?
    var restartedOldQueue = false
    /// Counts the changes, to notice an answer older than the last one.
    var settingEdits: [SharedSetting: Int] = [:]
    var settingDelay: TimeInterval = 0.6
    let settingWrites = DispatchQueue(label: "kget.settings.writes", qos: .userInitiated)

    // Main queue only.
    private var processes: [UUID: Process] = [:]
    private var lastStderrError: [UUID: String] = [:]
    private var cancellables = Set<AnyCancellable>()
    /// See `keepPaused`: nil until the saved downloads were read.
    var keepsPausedIn: UserDefaults?
    var keptPaused: [SavedDownload] = []
    /// Tests use one of their own.
    var pasteboard = NSPasteboard.general
    private var clipboardChangeCount = NSPasteboard.general.changeCount
    private var clipboardTimer: Timer?
    /// Downloads whose resume or retry waits for the interrupted process to exit,
    /// so two kget processes never write the same `.part`/`.kget` at once.
    private var pendingRelaunch: Set<UUID> = []
    /// Main queue only. Removed with "Delete File" before the engine said
    /// what it saved; until their process ends.
    private var removedRecordings: Set<UUID> = []
    /// What the run before this one recorded, until the next process starts.
    private var earlierRecordings: [UUID: [String: Any]] = [:]
    /// Where the kget binary is found; tests point it at a fake binary.
    var kgetBinaryPath: () -> String? = BinaryLocator.findKgetBinary
    
    init() {
        defaultDownloadPath = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first!
        loadSettings()
        startClipboardMonitoring()
        connectQueueCallbacks()
        $downloads.sink { [weak self] in self?.keepPaused($0) }.store(in: &cancellables)
    }
    
    // MARK: - Public API
    
    @discardableResult
    func startDownload(url: String, outputPath: String? = nil, advanced: Bool? = nil, verifyISO: Bool = false, expectedSHA256: String? = nil) -> Bool {
        let normalizedURL = DownloadValidator.normalize(url)
        if let validationError = DownloadValidator.validate(normalizedURL) {
            lastStartError = validationError
            return false
        }

        // Only an active download blocks a new one; finished items can be downloaded again.
        // The queue gives links back without the user and password. A row that
        // only has *** may be another file: that one is downloaded.
        if let existing = downloads.first(where: {
            [.pending, .downloading, .verifying, .extracting, .paused].contains($0.status)
                && Self.isSurelySameLink(normalizedURL, $0.wholeURL ?? $0.url)
        }) {
            selectedDownloadId = existing.id
            lastStartError = "This download is already in the list."
            DispatchQueue.main.async {
                if let index = self.downloads.firstIndex(where: { $0.id == existing.id }) {
                    let item = self.downloads.remove(at: index)
                    self.downloads.insert(item, at: 0)
                }
            }
            return false
        }

        let expectedSHA256 = expectedSHA256?.trimmingCharacters(in: .whitespacesAndNewlines)
        lastStartError = nil
        let config = DownloadConfiguration(
            url: normalizedURL,
            outputPath: outputPath ?? defaultDownloadPath.path,
            advanced: advanced ?? useAdvancedByDefault,
            verifyISO: verifyISO,
            verifyISOIntegrity: verifyISOIntegrity,
            expectedSHA256: expectedSHA256?.isEmpty == false ? expectedSHA256 : nil
        )
        
        let download = createDownload(from: config)

        DispatchQueue.main.async {
            self.downloads.insert(download, at: 0)
            self.selectedDownloadId = download.id
            self.submit([download])
        }
        return true
    }
    
    func cancelDownload(_ download: Download) {
        if let job = download.queueJobId { return queueAction("cancel", job) }
        if unconfirmed[download.id]?.step == .waiting { unconfirmed[download.id] = nil }
        updateStatus(for: download.id, to: .cancelled)
        DispatchQueue.main.async { self.pendingRelaunch.remove(download.id) }
        terminateProcess(for: download.id)
    }

    /// Pause = SIGINT: kget saves its resume state (.part / .kget) and exits.
    func pauseDownload(_ download: Download) {
        if let job = download.queueJobId { return queueAction("pause", job) }
        DispatchQueue.main.async {
            guard let process = self.processes[download.id], process.isRunning,
                  let index = self.downloads.firstIndex(where: { $0.id == download.id }),
                  self.downloads[index].status == .downloading else { return }
            self.downloads[index].status = .paused
            self.downloads[index].speed = ""
            self.downloads[index].eta = ""
            process.interrupt()
        }
    }

    /// Resume = run the same download again with `-c`. Does nothing unless the
    /// download is still paused, so a double click or a repeated Resume All
    /// starts only one process.
    func resumeDownload(_ download: Download) {
        if let job = download.queueJobId { return queueAction("resume", job) }
        if download.linkSecretRemoved { return needsLinkFor = download.filename }
        if endedMeanwhile(download) { return }
        DispatchQueue.main.async {
            guard let index = self.downloads.firstIndex(where: { $0.id == download.id }),
                  self.downloads[index].canResume else { return }
            self.downloads[index].status = .pending
            self.downloads[index].error = nil
            self.relaunch(download.id)
        }
    }

    /// Pauses every download that can be paused (same rule as the per-row button).
    func pauseAll() {
        downloads.filter(\.canPause).forEach(pauseDownload)
    }

    /// Resumes every paused download.
    func resumeAll() {
        downloads.filter(\.canResume).forEach(resumeDownload)
    }

    func retryDownload(_ download: Download) {
        if download.linkSecretRemoved { return needsLinkFor = download.filename }
        if let job = download.queueJobId { return queueAction("resume", job) }
        if endedMeanwhile(download) { return }
        DispatchQueue.main.async {
            // The daemon may still take it (cancelled before its answer).
            guard self.unconfirmed[download.id] == nil,
                  let index = self.downloads.firstIndex(where: { $0.id == download.id }),
                  [.failed, .cancelled, .completed].contains(self.downloads[index].status) else { return }
            self.downloads[index].status = .pending
            self.downloads[index].progress = 0
            self.downloads[index].error = nil
            self.downloads[index].expectedBytes = 0
            self.relaunch(download.id)
        }
    }

    /// Main queue only. Starts the download again with `-c` (turbo downloads
    /// resume from their .kget state, simple ones from their .part file). If the
    /// previous process is still exiting after SIGINT, waits for it: its
    /// termination handler calls this again.
    private func relaunch(_ id: UUID) {
        // Before the new run says it started: "Delete File" works until then.
        if let index = downloads.firstIndex(where: { $0.id == id }) {
            if downloads[index].isRecording { earlierRecordings[id] = downloads[index].savedFile }
            downloads[index].forgetSavedFile()
        }
        if let process = processes[id], process.isRunning {
            pendingRelaunch.insert(id)
            return
        }
        pendingRelaunch.remove(id)
        // The old process may have exited without its termination handler having
        // run yet. It is not the current one from here on: that handler would
        // take its exit code for the end of the new run, which starts later. It
        // leaves this alone then, so clear it or it leaks into the new run.
        processes.removeValue(forKey: id)
        lastStderrError.removeValue(forKey: id)
        guard let current = downloads.first(where: { $0.id == id }) else { return }
        executeDownload(current, advanced: current.isAdvanced, extraArgs: ["-c"])
    }
    
    /// With `deleteFile`, deletes only what this download is known to have
    /// saved: another file may already have the name it would get.
    func deleteDownload(_ download: Download, deleteFile: Bool = false) {
        // The caller's copy may be from before the daemon confirmed it.
        guard let download = downloads.first(where: { $0.id == download.id }) else { return }
        if let job = download.queueJobId {
            return removeJob(job, status: download.status, deleteFile: deleteFile)
        }
        cancelDownload(download)
        let earlier = earlierRecordings.removeValue(forKey: download.id)
        if unconfirmed[download.id] != nil {
            unconfirmed[download.id]?.deletesFile = deleteFile
        } else if deleteFile, var saved = download.savedFile {
            saved["state"] = "completed"
            tellFileStayed(Self.deleteSavedFile(
                of: saved, stoppedVideo: download.isVideo && [.paused, .cancelled].contains(download.status)))
        } else if deleteFile, let earlier {
            tellRecordingStayed(earlier)
        } else if deleteFile, download.isVideo, processes[download.id] != nil {
            removedRecordings.insert(download.id)
        }
        DispatchQueue.main.async { self.downloads.removeAll { $0.id == download.id } }
    }
    
    /// Nil, when nothing stayed, does not take away a notice not read yet.
    func tellFileStayed(_ notice: String?) {
        if let notice { fileNotice = notice }
    }

    /// Of a live stream that stopped; `saved` is its event. Deletes nothing.
    private func tellRecordingStayed(_ saved: [String: Any]) {
        var stopped = saved
        stopped["state"] = "cancelled"
        stopped["protocol"] = "video"
        tellFileStayed(Self.deleteSavedFile(of: stopped))
    }

    func clearCompleted() {
        let finished = downloads.filter { [.completed, .cancelled, .failed].contains($0.status) }
        downloads.removeAll { $0.queueJobId == nil && [.completed, .cancelled, .failed].contains($0.status) }
        // The daemon's jobs leave the list when it removes them.
        finished.filter { $0.queueJobId != nil }.forEach { deleteDownload($0) }
    }

    func cancelSelectedDownload() {
        guard let selectedDownloadId,
              let download = downloads.first(where: { $0.id == selectedDownloadId }),
              download.canCancel else { return }
        cancelDownload(download)
    }

    func deleteSelectedDownload() {
        guard let selectedDownloadId,
              let download = downloads.first(where: { $0.id == selectedDownloadId }) else { return }
        deleteDownload(download, deleteFile: false)
    }

    /// Without the user and password: a copied link is often sent to others.
    func copyURL(_ download: Download) { copyText(UrlPattern.shown(download.wholeURL ?? download.url)) }

    func copyText(_ text: String) {
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    func copySHA256(_ download: Download) {
        guard let checksum = download.sha256Checksum else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(checksum, forType: .string)
    }

    /// The person may have moved or deleted one in Finder.
    func checkRecordings() {
        for index in downloads.indices where downloads[index].isRecording {
            var row = downloads[index]
            row.checkRecording()
            if row.recordingExists != downloads[index].recordingExists { downloads[index] = row }
        }
    }

    func openFile(_ download: Download) {
        checkRecordings()
        guard FileManager.default.fileExists(atPath: download.fullFilePath) else {
            openFolder(download)
            return
        }
        NSWorkspace.shared.open(URL(fileURLWithPath: download.fullFilePath))
    }

    func openFolder(_ download: Download) {
        checkRecordings()
        let fileURL = URL(fileURLWithPath: download.fullFilePath)
        if FileManager.default.fileExists(atPath: download.fullFilePath) {
            NSWorkspace.shared.selectFile(fileURL.path, inFileViewerRootedAtPath: fileURL.deletingLastPathComponent().path)
        } else {
            NSWorkspace.shared.open(URL(fileURLWithPath: download.outputPath))
        }
    }
    
    /// Load the history through `kget --history --json` (stored in SQLite
    /// since KGet 1.8), so the app never depends on the storage format.
    func loadHistory() {
        guard let binaryPath = kgetBinaryPath() else {
            loadLegacyHistoryFile()
            return
        }
        let env = buildEnvironment()
        DispatchQueue.global(qos: .userInitiated).async {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: binaryPath)
            process.arguments = ["--history", "--json", "--history-limit", "1000"]
            process.environment = env
            let pipe = Pipe()
            process.standardOutput = pipe
            process.standardError = FileHandle.nullDevice
            var entries: [HistoryEntry]?
            do {
                try process.run()
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                if process.terminationStatus == 0 {
                    entries = try? JSONDecoder().decode([HistoryEntry].self, from: data)
                }
            } catch {
                entries = nil
            }
            DispatchQueue.main.async {
                if let entries = entries {
                    self.historyEntries = entries.sorted { $0.createdAt > $1.createdAt }
                } else {
                    // kget older than 1.8 (no --json): read its history.json
                    self.loadLegacyHistoryFile()
                }
            }
        }
    }

    private func loadLegacyHistoryFile() {
        let historyURL: URL
        if let dir = ProcessInfo.processInfo.environment["KGET_CONFIG_DIR"], !dir.isEmpty {
            historyURL = URL(fileURLWithPath: dir).appendingPathComponent("history.json")
        } else {
            guard let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first else { return }
            historyURL = appSupport.appendingPathComponent("kget/history.json")
        }
        guard let data = try? Data(contentsOf: historyURL),
              let entries = try? JSONDecoder().decode([HistoryEntry].self, from: data) else { return }
        historyEntries = entries.sorted { $0.createdAt > $1.createdAt }
    }

    /// The text a link from outside the app stands for: the original URL of a
    /// kget://download?url=... link (what the Share Extension sends), https for
    /// the older kget://host/path form, the link itself for magnet and WebDAV,
    /// the path of a file. Nil for anything else.
    static func linkText(from url: URL) -> String? {
        switch url.scheme?.lowercased() {
        case "kget":
            if url.host == "download" {
                return URLComponents(url: url, resolvingAgainstBaseURL: false)?
                    .queryItems?.first(where: { $0.name == "url" })?.value
            }
            var comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
            comps?.scheme = "https"
            return comps?.url?.absoluteString
        case "magnet", "webdav", "webdavs":
            return url.absoluteString
        default:
            return url.isFileURL ? url.path : nil
        }
    }

    /// Puts a link from outside the app in the New Download sheet and brings
    /// the app forward; the download starts only when the person clicks
    /// Download, as in the Linux and Windows app.
    func offerLink(_ url: URL) {
        guard let text = Self.linkText(from: url) else { return }
        offerInSheet(DownloadValidator.normalize(text))
    }

    func offerInSheet(_ link: String) {
        incomingLink = link
        showNewDownloadSheet = true
        // NSApp is nil outside the app (unit tests).
        guard let app = NSApp else { return }
        app.activate(ignoringOtherApps: true)
        app.windows.first(where: { $0.canBecomeMain })?.makeKeyAndOrderFront(nil)
        // onOpenURL opens the window when there is none; should none show up,
        // say where the link went rather than keep it out of sight.
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self, self.incomingLink != nil,
                  !app.windows.contains(where: { $0.isVisible && $0.canBecomeMain }) else { return }
            self.sendNotification(title: "Link received", body: "Open KGet to download it.")
        }
    }

    func dismissClipboardURL() {
        clipboardDetectedURL = nil
    }

    func isDownloadableURL(_ string: String) -> Bool {
        let t = string.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.hasPrefix("http://") || t.hasPrefix("https://")
            || t.hasPrefix("ftp://") || t.hasPrefix("sftp://")
            || t.hasPrefix("webdav://") || t.hasPrefix("webdavs://")
            || t.lowercased().hasPrefix("magnet:?")
    }

    /// Mirrors `kget::ytdlp::is_video_url` (the binary reports the final
    /// protocol in its `started` event).
    func isVideoURL(_ string: String) -> Bool {
        let hosts = [
            "youtube.com/watch", "youtube.com/shorts", "youtu.be/",
            "vimeo.com/", "dailymotion.com/video", "twitch.tv/",
            "twitter.com/i/status", "x.com/i/status",
            "instagram.com/reel", "instagram.com/p/",
            "tiktok.com/", "facebook.com/watch", "facebook.com/videos",
            "bilibili.com/video", "rumble.com/v", "odysee.com/@",
        ]
        let lower = string.lowercased()
        return hosts.contains(where: { lower.contains($0) })
    }

    func isWebDAVURL(_ string: String) -> Bool {
        let lower = string.lowercased()
        return lower.hasPrefix("webdav://") || lower.hasPrefix("webdavs://")
    }

    func saveSettings() {
        UserDefaults.standard.set(defaultDownloadPath.path, forKey: "defaultDownloadPath")
        UserDefaults.standard.set(isMenuBarOnly, forKey: "isMenuBarOnly")
        UserDefaults.standard.set(verifyISOIntegrity, forKey: "verifyISOIntegrity")
        UserDefaults.standard.set(showNotifications, forKey: "showNotifications")
        UserDefaults.standard.set(useAdvancedByDefault, forKey: "useAdvancedByDefault")
        UserDefaults.standard.set(speedLimitKBPerSecond, forKey: "speedLimitKBPerSecond")
        UserDefaults.standard.set(autoExtract, forKey: "autoExtract")
        UserDefaults.standard.set(videoQuality, forKey: "videoQuality")
        UserDefaults.standard.set(ytdlpPath, forKey: "ytdlpPath")
        UserDefaults.standard.set(autoReferer, forKey: "autoReferer")
        UserDefaults.standard.set(hideLinkSecrets, forKey: "hideLinkSecrets")
    }

    /// Run `kget --doctor` with the same environment used for downloads.
    func runDiagnostics() {
        guard let binaryPath = BinaryLocator.findKgetBinary() else {
            diagnostics = "kget binary not found (looked in the app bundle, /opt/homebrew/bin, /usr/local/bin and ~/.cargo/bin)."
            return
        }
        let env = buildEnvironment()
        DispatchQueue.global(qos: .userInitiated).async {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: binaryPath)
            process.arguments = ["--doctor"]
            process.environment = env
            let pipe = Pipe()
            process.standardOutput = pipe
            process.standardError = pipe
            var output = ""
            do {
                try process.run()
                let data = pipe.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                output = String(data: data, encoding: .utf8) ?? ""
            } catch {
                output = "Failed to run kget: \(error.localizedDescription)"
            }
            DispatchQueue.main.async { self.diagnostics = "Binary: \(binaryPath)\n" + output }
        }
    }
    
    // MARK: - Clipboard Monitoring

    private func startClipboardMonitoring() {
        clipboardTimer = Timer.scheduledTimer(withTimeInterval: 1.5, repeats: true) { [weak self] _ in
            self?.checkClipboard()
        }
        if let timer = clipboardTimer {
            RunLoop.main.add(timer, forMode: .common)
        }
    }

    func checkClipboard() {
        let currentCount = pasteboard.changeCount
        guard currentCount != clipboardChangeCount else { return }
        clipboardChangeCount = currentCount
        guard let string = pasteboard.string(forType: .string) else { return }
        let trimmed = string.trimmingCharacters(in: .whitespacesAndNewlines)
        guard isDownloadableURL(trimmed) else { return }
        guard !downloads.contains(where: { Self.isSurelySameLink(trimmed, $0.wholeURL ?? $0.url) }) else { return }
        guard clipboardDetectedURL != trimmed else { return }
        DispatchQueue.main.async { self.clipboardDetectedURL = trimmed }
    }

    // MARK: - Private Helpers

    func createDownload(url: String, outputPath: String, advanced: Bool) -> Download {
        createDownload(from: DownloadConfiguration(
            url: url, outputPath: outputPath, advanced: advanced, verifyISO: false,
            verifyISOIntegrity: verifyISOIntegrity, expectedSHA256: nil))
    }

    private func createDownload(from config: DownloadConfiguration) -> Download {
        let filename = DownloadValidator.isTorrentFile(config.url) && !config.url.contains("://")
            ? ((config.url as NSString).lastPathComponent as NSString).deletingPathExtension
            : FilenameExtractor.extract(from: config.url)
        let fullPath = (config.outputPath as NSString).appendingPathComponent(filename)
        
        return Download(
            id: UUID(),
            url: config.url,
            outputPath: config.outputPath,
            fullFilePath: fullPath,
            status: .pending,
            progress: 0,
            speed: "",
            eta: "",
            isISO: config.url.lowercased().hasSuffix(".iso"),
            isTorrent: config.isTorrent,
            verifyIntegrity: config.shouldVerify,
            expectedSHA256: config.expectedSHA256,
            isAdvanced: config.effectiveAdvanced,
            activeConnections: config.advanced ? 4 : 1
        )
    }
    
    private func updateDownload(_ id: UUID, modifier: @escaping (inout Download) -> Void) {
        DispatchQueue.main.async {
            guard let index = self.downloads.firstIndex(where: { $0.id == id }) else { return }
            modifier(&self.downloads[index])
        }
    }
    
    private func updateStatus(for id: UUID, to status: DownloadStatus) {
        updateDownload(id) { $0.status = status }
    }
    
    private func terminateProcess(for id: UUID) {
        DispatchQueue.main.async {
            // SIGINT lets kget keep its partial data for a later retry.
            self.processes[id]?.interrupt()
        }
    }
    
    private func loadSettings() {
        if let path = UserDefaults.standard.string(forKey: "defaultDownloadPath") {
            defaultDownloadPath = URL(fileURLWithPath: path)
        }
        isMenuBarOnly = UserDefaults.standard.bool(forKey: "isMenuBarOnly")
        if UserDefaults.standard.object(forKey: "verifyISOIntegrity") != nil {
            verifyISOIntegrity = UserDefaults.standard.bool(forKey: "verifyISOIntegrity")
        }
        if UserDefaults.standard.object(forKey: "showNotifications") != nil {
            showNotifications = UserDefaults.standard.bool(forKey: "showNotifications")
        }
        useAdvancedByDefault = UserDefaults.standard.bool(forKey: "useAdvancedByDefault")
        speedLimitKBPerSecond = UserDefaults.standard.string(forKey: "speedLimitKBPerSecond") ?? ""
        if UserDefaults.standard.object(forKey: "autoExtract") != nil {
            autoExtract = UserDefaults.standard.bool(forKey: "autoExtract")
        }
        videoQuality = UserDefaults.standard.string(forKey: "videoQuality") ?? "best"
        ytdlpPath = UserDefaults.standard.string(forKey: "ytdlpPath") ?? ""
        autoReferer = UserDefaults.standard.object(forKey: "autoReferer") as? Bool ?? true
        hideLinkSecrets = UserDefaults.standard.object(forKey: "hideLinkSecrets") as? Bool ?? true
        LinkSecrets.areHidden = hideLinkSecrets
    }
    
    func verifyISOChecksum(_ download: Download) {
        guard download.status == .completed, download.isISO else { return }
        
        updateDownload(download.id) { dl in
            dl.status = .verifying
            dl.verifyingAlgorithm = "sha256"
            dl.progress = 0
            dl.verificationProgress = 0
        }
        
        performVerification(for: download)
    }
    
    private func performVerification(for download: Download) {
        let downloadId = download.id
        let filePath = download.fullFilePath
        let fileSize = getFileSize(filePath)
        
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let calculator = SHA256Calculator(filePath: filePath, fileSize: fileSize) { progress in
                self?.updateDownload(downloadId) { dl in
                    dl.progress = progress
                    dl.verificationProgress = progress
                }
            }
            
            let checksum = calculator.calculate()
            
            DispatchQueue.main.async {
                self?.updateDownload(downloadId) { dl in
                    dl.sha256Checksum = checksum
                    dl.status = .completed
                    dl.progress = 100
                    dl.verificationProgress = 100
                }
                self?.sendNotification(title: "ISO Verification Complete", body: "SHA256: \(String(checksum?.prefix(16) ?? ""))…")
            }
        }
    }
    
    /// Pauses every process the app runs (SIGINT, as Pause does) and calls
    /// `done` when they are gone, or after 30 seconds.
    func interruptAll(done: @escaping () -> Void) {
        for index in downloads.indices where downloads[index].queueJobId == nil && downloads[index].isInFlight {
            downloads[index].status = .paused
            downloads[index].speed = ""
            downloads[index].eta = ""
        }
        pendingRelaunch.removeAll()
        processes.values.filter(\.isRunning).forEach { $0.interrupt() }
        waitForProcesses(until: Date().addingTimeInterval(30), done: done)
    }

    private func waitForProcesses(until deadline: Date, done: @escaping () -> Void) {
        if Date() >= deadline || !processes.values.contains(where: \.isRunning) { return done() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
            self?.waitForProcesses(until: deadline, done: done)
        }
    }

    // MARK: - Download Execution
    
    func executeDownload(_ download: Download, advanced: Bool, extraArgs: [String] = []) {
        guard let binaryPath = kgetBinaryPath() else {
            updateDownload(download.id) { $0.status = .failed; $0.error = "kget binary not found" }
            return
        }

        let process = Process()
        process.executableURL = URL(fileURLWithPath: binaryPath)
        process.arguments = buildArguments(for: download, advanced: advanced, extraArgs: extraArgs)
        process.environment = buildEnvironment()
        let readers = setupOutputHandlers(for: process, downloadId: download.id)
        setupTerminationHandler(for: process, readers: readers, downloadId: download.id)
        runProcess(process, for: download)
    }

    /// Options first, then "--" and the link, so nothing in the link is ever
    /// read as an option of kget-bin.
    func buildArguments(for download: Download, advanced: Bool, extraArgs: [String] = []) -> [String] {
        options(for: download, advanced: advanced) + extraArgs + ["--", download.url]
    }

    private func options(for download: Download, advanced: Bool) -> [String] {
        // Machine-readable events; never parse localized text.
        var args = ["--jsonl"]

        if isVideoURL(download.url) {
            // Route through yt-dlp; output dir is the parent folder
            let outputDir = (download.fullFilePath as NSString).deletingLastPathComponent
            return args + ["--ytdlp", "--quality", videoQuality, "-O", outputDir]
        }

        if download.isTorrent {
            args.append(contentsOf: ["-O", download.outputPath])
        } else {
            args.append(contentsOf: ["-O", download.fullFilePath])
        }
        if advanced && !isWebDAVURL(download.url) && !download.isTorrent {
            args.append("-a")
        }

        // Always pass the limit (0 = unlimited) so a value saved by older
        // versions in config.json can never stick.
        args.append(contentsOf: ["-l", "\(speedLimitBytesPerSecond() ?? 0)"])
        if let expectedSHA256 = download.expectedSHA256 {
            args.append(contentsOf: ["--sha256", expectedSHA256])
        }
        if autoExtract && isArchiveFilename(download.filename) {
            args.append("--extract")
        }
        return args
    }

    func isArchiveFilename(_ name: String) -> Bool {
        let n = name.lowercased()
        return n.hasSuffix(".zip") || n.hasSuffix(".tar.gz") || n.hasSuffix(".tgz")
            || n.hasSuffix(".tar.bz2") || n.hasSuffix(".tbz2")
            || n.hasSuffix(".tar.xz") || n.hasSuffix(".txz")
            || n.hasSuffix(".7z")
    }

    func speedLimitBytesPerSecond() -> Int? {
        let trimmed = speedLimitKBPerSecond.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let kb = Int(trimmed), kb > 0 else { return nil }
        let bytes = kb.multipliedReportingOverflow(by: 1024)
        return bytes.overflow ? nil : bytes.partialValue
    }

    func buildEnvironment() -> [String: String] {
        var env = ProcessInfo.processInfo.environment

        // GUI apps get a minimal PATH from launchd; add the usual install
        // locations (Homebrew Apple Silicon/Intel, MacPorts, pipx/pip --user).
        let extraPaths = [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/opt/local/bin",
            NSHomeDirectory() + "/.local/bin",
        ]
        let currentPath = env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        let existing = Set(currentPath.split(separator: ":").map(String.init))
        let missing = extraPaths.filter { !existing.contains($0) }
        env["PATH"] = (missing + [currentPath]).joined(separator: ":")

        // A yt-dlp path chosen in Settings wins over auto-detection.
        let customYtdlp = ytdlpPath.trimmingCharacters(in: .whitespacesAndNewlines)
        if !customYtdlp.isEmpty {
            env["KGET_YTDLP_PATH"] = (customYtdlp as NSString).expandingTildeInPath
        }

        env["LANG"] = "en_US.UTF-8"
        env["TERM"] = "dumb"
        return env
    }

    private func setupOutputHandlers(for process: Process, downloadId: UUID) -> [OutputReader] {
        let stdoutPipe = Pipe()
        let stderrPipe = Pipe()
        process.standardOutput = stdoutPipe
        process.standardError = stderrPipe

        let readers = [OutputReader(stdoutPipe, isStderr: false), OutputReader(stderrPipe, isStderr: true)]
        readers.forEach { listen(to: $0, of: process, downloadId: downloadId) }
        return readers
    }

    /// Until something comes for the main queue. That waits until the main
    /// queue is done with it: a program that writes faster than the app shows
    /// it waits too, with its pipe full, instead of holding the window.
    private func listen(to reader: OutputReader, of process: Process, downloadId: UUID) {
        reader.handle.readabilityHandler = { [weak self, weak process, weak reader] _ in
            guard let self, let process, let reader else { return }
            self.readOutput(reader, of: process, downloadId: downloadId)
        }
    }

    /// Never on the main queue.
    private func readOutput(_ reader: OutputReader, of process: Process, downloadId: UUID, isLast: Bool = false) {
        reader.read(isLast: isLast) { output, isClosed in
            // Closed: the handler would be called again and again.
            if isClosed || !output.isEmpty { reader.handle.readabilityHandler = nil }
            guard !output.isEmpty else { return }
            DispatchQueue.main.async {
                guard self.processes[downloadId] === process else { return }
                self.show(output, downloadId: downloadId)
                if !isClosed, !isLast { self.listen(to: reader, of: process, downloadId: downloadId) }
            }
        }
    }

    /// Main queue only.
    private func show(_ output: OutputReader.Output, downloadId: UUID) {
        if let error = output.error { lastStderrError[downloadId] = error }
        output.events.forEach { handle($0, downloadId: downloadId) }
    }

    /// Main queue only.
    private func handle(_ ev: KEvent, downloadId: UUID) {
        let isReplaced = pendingRelaunch.contains(downloadId)
        if ev.event == "saved", !(ev.raw["kept_existing"] is Bool) {
            if removedRecordings.remove(downloadId) != nil {
                tellRecordingStayed(ev.raw)
            } else if isReplaced, downloads.first(where: { $0.id == downloadId })?.isVideo == true {
                earlierRecordings[downloadId] = ev.raw
            }
        }
        // The rest of what a process that is being replaced says is not of
        // the new run.
        guard !isReplaced, let index = downloads.firstIndex(where: { $0.id == downloadId }) else { return }
        Self.apply(ev, to: &downloads[index])
    }

    /// Shared by the app's own processes and the daemon's jobs, which report
    /// the same events.
    static func apply(_ ev: KEvent, to dl: inout Download) {
        switch ev.event {
        case "started":
            dl.forgetSavedFile()
            dl.isVideo = ev.string("protocol") == "video"
            dl.engineURL = ev.string("url")
            dl.engineURLIsWhole = !dl.runHidesSecrets
            if dl.status == .pending { dl.status = .downloading }
        case "meta":
            if let total = ev.int64("total") {
                dl.expectedBytes = total
                dl.totalSize = Formatters.formatBytes(total)
            }
        case "progress":
            if ![.paused, .cancelled, .verifying, .extracting].contains(dl.status) {
                dl.status = .downloading
            }
            if let percent = ev.double("percent"), dl.isTorrent || percent >= dl.progress {
                dl.progress = percent
            }
            if let bytes = ev.int64("bytes"), bytes > 0 {
                dl.downloadedSize = Formatters.formatBytes(bytes)
            }
            if let total = ev.int64("total") {
                dl.expectedBytes = total
                dl.totalSize = Formatters.formatBytes(total)
            }
            if let speed = ev.double("speed_bps"), speed > 0 {
                dl.speed = Formatters.formatSpeed(speed)
                dl.speedRaw = speed
                dl.speedHistory.append(speed)
                if dl.speedHistory.count > 30 { dl.speedHistory.removeFirst() }
            }
            if let eta = ev.double("eta_secs") {
                dl.eta = Formatters.formatTime(eta)
            }
        case "phase":
            // Structured post-transfer phase (kget 1.8+).
            dl.reportsPhases = true
            switch ev.string("phase") {
            case "verifying":
                dl.status = .verifying
                dl.verifyingAlgorithm = ev.string("algorithm")
            case "extracting":
                dl.status = .extracting
            default:
                break
            }
        case "status":
            // Fallback for binaries older than 1.8, which only announce
            // hashing through a human-readable status message.
            if !dl.reportsPhases, let message = ev.string("message"),
               message.contains("SHA256") || message.contains("Calculating") {
                dl.status = .verifying
                dl.verifyingAlgorithm = "sha256"
            }
        case "files":
            dl.torrentFiles = ev.array("files").enumerated().map { idx, file in
                TorrentFile(
                    id: idx,
                    name: file["name"] as? String ?? "file_\(idx)",
                    size: (file["size"] as? NSNumber)?.int64Value ?? 0,
                    downloaded: 0,
                    progress: 0
                )
            }
        case "file_progress":
            for file in ev.array("files") {
                guard let idx = (file["idx"] as? NSNumber)?.intValue, idx < dl.torrentFiles.count else { continue }
                dl.torrentFiles[idx].downloaded = (file["downloaded"] as? NSNumber)?.int64Value ?? 0
                dl.torrentFiles[idx].progress = (file["pct"] as? NSNumber)?.doubleValue ?? 0
            }
        case "torrent_stats":
            // Swarm summary (kget 1.8+): peers, upload speed, ratio, seeding.
            var parts = ["\(ev.int64("peers") ?? 0) peers"]
            if let up = ev.double("upload_bps") { parts.append("↑ \(Formatters.formatSpeed(up))") }
            if let ratio = ev.double("ratio") { parts.append(String(format: "ratio %.2f", ratio)) }
            if ev.bool("seeding") == true { parts.append("seeding") }
            dl.torrentStats = parts.joined(separator: " · ")
            dl.stall = ev.string("stall")
            dl.stalledSecs = ev.int64("stalled_secs") ?? 0
            if dl.stallNotice != nil {
                // Of the last data that came, minutes ago perhaps.
                dl.speed = ""
                dl.eta = ""
            }
        case "verified":
            if ev.bool("ok") == true, let hash = ev.string("hash"), ev.string("algorithm") == "sha256" {
                dl.sha256Checksum = hash
            }
        case "saved":
            dl.savedFile = ev.raw
            dl.showsSavedFile = true
            if let path = ev.string("path") { dl.fullFilePath = path }
            dl.showsRecording(kept: ev.raw["kept_existing"])
            if let bytes = ev.int64("bytes") { dl.downloadedSize = Formatters.formatBytes(bytes) }
        case "completed":
            dl.progress = 100
        case "error":
            if let message = ev.string("message") { dl.error = message }
            dl.noteFileInUse(ev)
        default:
            break
        }
    }

    private func setupTerminationHandler(for process: Process, readers: [OutputReader], downloadId: UUID) {
        // terminationHandler runs on a background thread: hop to the main queue.
        process.terminationHandler = { [weak self] proc in
            let status = proc.terminationStatus
            // What it wrote last may still be in its pipes: a `saved` or `error`
            // event comes right before the exit.
            readers.forEach { self?.readOutput($0, of: proc, downloadId: downloadId, isLast: true) }
            DispatchQueue.main.async {
                guard let self else { return }
                // Only the current process decides the download's state.
                guard self.processes[downloadId] === proc else {
                    Self.detachPipes(of: proc)
                    return
                }
                self.cleanupProcess(downloadId: downloadId, process: proc)
                if self.pendingRelaunch.contains(downloadId) {
                    // A resume or retry was waiting for this exit; it replaces
                    // whatever this interrupted run would have reported.
                    self.lastStderrError.removeValue(forKey: downloadId)
                    self.relaunch(downloadId)
                } else {
                    self.finalizeDownload(downloadId: downloadId, exitCode: status)
                }
            }
        }
    }

    /// Main queue only.
    private static func detachPipes(of process: Process) {
        (process.standardOutput as? Pipe)?.fileHandleForReading.readabilityHandler = nil
        (process.standardError as? Pipe)?.fileHandleForReading.readabilityHandler = nil
    }

    /// Until it ended: a paused one still writes for a moment.
    func hasProcess(_ id: UUID) -> Bool { processes[id] != nil }

    /// Main queue only. `process` must be the download's current process.
    private func cleanupProcess(downloadId: UUID, process: Process) {
        Self.detachPipes(of: process)
        if processes[downloadId] === process {
            processes.removeValue(forKey: downloadId)
        }
        removedRecordings.remove(downloadId)
    }

    /// Main queue only. Success or failure is decided by the exit code.
    private func finalizeDownload(downloadId: UUID, exitCode: Int32) {
        defer { keepPaused(downloads) }
        let stderrError = lastStderrError.removeValue(forKey: downloadId)
        guard let index = downloads.firstIndex(where: { $0.id == downloadId }) else { return }
        let status = downloads[index].status
        // The engine reports the stop itself as an error.
        if status == .paused, exitCode == 130 { downloads[index].error = nil }
        if status == .cancelled || status == .paused { return }

        if exitCode == 0 {
            downloads[index].leftRunningSince = nil // the file is of this one
            handleSuccessfulCompletion(at: index)
        } else if exitCode == 130 {
            downloads[index].status = .cancelled
        } else {
            downloads[index].status = .failed
            if downloads[index].error == nil {
                downloads[index].error = stderrError ?? "Download failed (exit code: \(exitCode))"
            }
        }
    }

    private func handleSuccessfulCompletion(at index: Int) {
        downloads[index].status = .completed
        downloads[index].progress = 100
        downloads[index].error = nil
        downloads[index].speed = ""
        downloads[index].eta = ""
        let fileSize = getFileSize(downloads[index].fullFilePath)
        if fileSize > 0 {
            downloads[index].downloadedSize = Formatters.formatBytes(fileSize)
        }

        let download = downloads[index]
        // The binary already hashed the file when --sha256 was given.
        if download.verifyIntegrity && download.isISO && download.sha256Checksum == nil {
            verifyISOChecksum(download)
        } else {
            sendNotification(title: "Download Complete", body: download.filename)
        }
    }

    private func runProcess(_ process: Process, for download: Download) {
        DispatchQueue.main.async {
            // Cancelled while it waited to start (canCancel covers .pending).
            if self.downloads.first(where: { $0.id == download.id })?.status == .cancelled { return }
            do {
                try process.run()
                self.processes[download.id] = process
                self.earlierRecordings.removeValue(forKey: download.id)
                if let index = self.downloads.firstIndex(where: { $0.id == download.id }) {
                    self.downloads[index].runHidesSecrets = LinkSecrets.areHidden
                    self.downloads[index].status = .downloading
                }
            } catch {
                if let index = self.downloads.firstIndex(where: { $0.id == download.id }) {
                    self.downloads[index].status = .failed
                    self.downloads[index].error = error.localizedDescription
                }
            }
        }
    }

    private func getFileSize(_ path: String) -> Int64 {
        (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? Int64) ?? 0
    }

    // MARK: - Notifications
    
    func sendNotification(title: String, body: String) {
        guard showNotifications else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
    }
}

// MARK: - Models

struct TorrentFile: Identifiable {
    let id: Int
    var name: String
    var size: Int64
    var downloaded: Int64
    var progress: Double
    
    var sizeFormatted: String { Formatters.formatBytes(size) }
    var downloadedFormatted: String { Formatters.formatBytes(downloaded) }
}

struct Download: Identifiable {
    let id: UUID
    var url: String
    var outputPath: String
    var fullFilePath: String
    var status: DownloadStatus {
        didSet {
            // Why it stood still before a pause or a failure says nothing after it.
            if status != .downloading { stall = nil; stalledSecs = 0 }
        }
    }
    var progress: Double
    var speed: String
    var eta: String
    var totalSize: String
    var downloadedSize: String
    var expectedBytes: Int64
    var error: String?
    var isISO: Bool
    var isTorrent: Bool
    var verifyIntegrity: Bool
    var expectedSHA256: String?
    var sha256Checksum: String?
    var isAdvanced: Bool
    var activeConnections: Int
    var verificationProgress: Double
    var torrentFiles: [TorrentFile]
    var isExpanded: Bool
    var speedRaw: Double          // current bytes/s (for sparkline)
    var speedHistory: [Double]    // last 30 readings in bytes/s
    var verifyingAlgorithm: String?  // from `phase` events, e.g. "sha256"
    var reportsPhases: Bool          // the binary sends structured `phase` events
    var torrentStats: String?        // from `torrent_stats` events
    var stall: String?               // why a torrent receives nothing, from `torrent_stats`
    var stalledSecs: Int64 = 0       // for how long
    var queueJobId: UInt64?          // set when the daemon runs it, not the app
    var isSingleFile = false         // in the queue: not a torrent, video, model or Metalink
    var handedOff = false            // the daemon gave it to the system's torrent app
    var savedFile: [String: Any]?    // the app's own `saved` event: `path`, `kept_existing`
    var showsSavedFile = false       // name, size and path are of the file the last run saved
    var isVideo = false              // the engine downloads it with yt-dlp
    var isRecording = false          // the file it shows is what a stopped live stream recorded
    var recordingExists = false      // as of the last `checkRecording`
    var scheduledAt: Date?           // the daemon starts it no earlier than this

    /// The link as sent to the queue, whose `url` has *** in place of the
    /// secrets. Only in memory.
    var wholeURL: String?
    var engineURL: String?           // from `started` events, without secrets
    var engineURLIsWhole = false     // but that run did not hide them
    var runHidesSecrets = true       // the setting when its kget started
    var secretCleaned = false        // the saved list lost it: turning the setting off does not bring it back
    var linkSecretRemoved = false    // the queue, or the saved list, no longer has the whole link
    var keepsWholeLink = false       // the list had it whole, until `whenOldLinksMayBeCleaned`
    var cameBackCut = false          // the saved list had no password or secret of its link
    var leftRunningSince: Date?      // the app ended without stopping its kget, which may have gone on

    /// The engine's text of a refusal because another download writes to the
    /// file. Known by the event's code: the daemon's list has only the text.
    var inUseError: String?

    mutating func noteFileInUse(_ error: KEvent) {
        if error.string("code") == "destination_in_use" { inUseError = error.string("message") }
    }

    /// For the row, which has three lines; `error` is the whole text.
    var shownError: String? {
        guard let error, error == inUseError else { return error }
        // Not "after it finishes": Retry would replace the complete file.
        return "Another download is already saving this file. Nothing was changed. "
            + "Try again only if it stops before the end."
    }

    /// For the screen; `url` may have a user, a password and other secrets.
    var shownURL: String {
        if queueJobId != nil { return UrlPattern.shown(url) }
        if LinkSecrets.areHidden, engineURLIsWhole { return LinkSecrets.shown(url) }
        return engineURL ?? LinkSecrets.shown(url)
    }

    /// Stays in the saved list until the person removes it or it downloads.
    var asksForLink: Bool { cameBackCut && status == .failed }

    /// What is saved of a link with a secret (`?token=...`); nil without one.
    /// Only the engine knows the names: until it gave its form, any query counts.
    var withoutLinkSecret: String? {
        if linkSecretRemoved { return url }
        guard LinkSecrets.areHidden || secretCleaned, !keepsWholeLink else { return nil }
        if let engineURL, !engineURLIsWhole { return engineURL.contains("***") ? engineURL : nil }
        let shown = LinkSecrets.withoutQuery(url)
        return shown == UrlPattern.shown(url) ? nil : shown
    }

    var copiesWithoutSecret: Bool { wholeURL == nil && queueJobId != nil && url.contains("***") }

    init(id: UUID, url: String, outputPath: String, fullFilePath: String, status: DownloadStatus,
         progress: Double, speed: String, eta: String, totalSize: String = "", downloadedSize: String = "",
         expectedBytes: Int64 = 0, error: String? = nil, isISO: Bool = false, isTorrent: Bool = false,
         verifyIntegrity: Bool = false, expectedSHA256: String? = nil, sha256Checksum: String? = nil, isAdvanced: Bool = false,
         activeConnections: Int = 1, verificationProgress: Double = 0, torrentFiles: [TorrentFile] = [],
         isExpanded: Bool = false) {
        self.id = id
        self.url = url
        self.outputPath = outputPath
        self.fullFilePath = fullFilePath
        self.status = status
        self.progress = progress
        self.speed = speed
        self.eta = eta
        self.totalSize = totalSize
        self.downloadedSize = downloadedSize
        self.expectedBytes = expectedBytes
        self.error = error
        self.isISO = isISO
        self.isTorrent = isTorrent
        self.verifyIntegrity = verifyIntegrity
        self.expectedSHA256 = expectedSHA256
        self.sha256Checksum = sha256Checksum
        self.isAdvanced = isAdvanced
        self.activeConnections = activeConnections
        self.verificationProgress = verificationProgress
        self.torrentFiles = torrentFiles
        self.isExpanded = isExpanded
        self.speedRaw = 0
        self.speedHistory = []
        self.verifyingAlgorithm = nil
        self.reportsPhases = false
        self.torrentStats = nil
    }
    
    /// The file list of a magnet link did not come yet: no size, no percent.
    var waitsForFiles: Bool { status == .downloading && stall == "metadata" }

    /// Why the card stands still, for the person. Peers often take 15 seconds
    /// to answer, so nothing is said before that. Same words as
    /// `TorrentStall::text` in the engine.
    var stallNotice: String? {
        guard status == .downloading, let stall, stalledSecs >= 15 else { return nil }
        let reason: String
        switch stall {
        case "metadata": reason = "Looking for peers that have this torrent"
        case "no_peers": reason = "No peers found yet"
        case "unreachable":
            reason = "No peer can be reached; this network may block BitTorrent, or the peers are offline"
        case "waiting": reason = "Connected, waiting for a peer to send data"
        default: reason = "Waiting for data" // a reason newer than this app
        }
        return "\(reason) (\(Formatters.formatTime(Double(stalledSecs)))). KGet keeps trying."
    }

    /// Real file name (from `Content-Disposition`/yt-dlp once the binary reports it).
    var filename: String {
        let name = (fullFilePath as NSString).lastPathComponent
        return name.isEmpty ? (URL(string: url)?.lastPathComponent ?? "download") : name
    }

    /// A new run of this download: the file the last one saved is not its
    /// file any more. Each recording of a live stream has a name of its own,
    /// known only when it stops. Other downloads keep the path: it is where
    /// they continue.
    mutating func forgetSavedFile() {
        guard showsSavedFile else { return }
        showsSavedFile = false
        savedFile = nil
        isRecording = false
        recordingExists = false
        guard isVideo else { return }
        fullFilePath = ((fullFilePath as NSString).deletingLastPathComponent as NSString)
            .appendingPathComponent(FilenameExtractor.extract(from: url))
        downloadedSize = ""
        totalSize = ""
        expectedBytes = 0
        progress = 0
    }

    /// `kept`: the `kept_existing` of its file. The engine leaves it out for
    /// the recording that a stopped live stream closed.
    mutating func showsRecording(kept: Any?) {
        isRecording = isVideo && !(kept is Bool)
        checkRecording()
    }

    /// As the `saved` event of the recording did, before the app closed.
    mutating func showRecording(path: String, bytes: Int64) {
        isVideo = true
        savedFile = ["path": path, "bytes": bytes]
        showsSavedFile = true
        fullFilePath = path
        showsRecording(kept: nil)
        if bytes > 0 { downloadedSize = Formatters.formatBytes(bytes) }
    }

    /// Not each time the row is drawn: the disk may be a slow one.
    mutating func checkRecording() { recordingExists = isRecording && fileExists }

    /// The file of any other download that stopped is not complete.
    var canOpenFile: Bool {
        status == .completed || ([.paused, .cancelled].contains(status) && recordingExists)
    }

    var fileExists: Bool { FileManager.default.fileExists(atPath: fullFilePath) }

    // Which controls apply, shared by the main window and the menu bar panel.
    // Torrents cannot pause: SIGINT keeps resume state only for HTTP transfers.
    var canPause: Bool {
        (status == .downloading || (status == .pending && queueJobId != nil)) && !isTorrent
    }
    var canResume: Bool { status == .paused }
    /// Includes .pending, so a resume waiting on a slow-to-exit process can be cancelled.
    /// The daemon does not cancel a paused job: it is resumed or removed.
    var canCancel: Bool {
        [.pending, .downloading].contains(status) || (status == .paused && queueJobId == nil)
    }
    /// The daemon continues a job that stopped; one that finished runs again as
    /// a new job (`isRepeatable`).
    var canRestart: Bool {
        [.failed, .cancelled].contains(status) || (status == .completed && queueJobId == nil)
    }
    /// What `canRestart` offers, in the menu.
    var restartTitle: String { status == .completed ? "Download Again" : "Retry" }
    /// The bar of the step under way.
    var shownProgress: Double { status == .verifying ? verificationProgress : progress }
    /// See `DownloadManager.canRepeat`.
    var isRepeatable: Bool { status == .completed && queueJobId != nil && !handedOff }
    /// "Starts at 14:30", for a job waiting for its time.
    var startsAt: String? {
        guard status == .pending, let scheduledAt, scheduledAt > Date() else { return nil }
        let sameDay = Calendar.current.isDateInToday(scheduledAt)
        return "Starts at " + scheduledAt.formatted(date: sameDay ? .omitted : .abbreviated, time: .shortened)
    }
    /// Shown in the window's Active list and in the menu bar panel.
    var isInFlight: Bool { [.pending, .downloading, .paused, .verifying, .extracting].contains(status) }
    var fileSize: String? {
        guard let size = try? FileManager.default.attributesOfItem(atPath: fullFilePath)[.size] as? UInt64 else { return nil }
        return Formatters.formatBytes(Int64(size))
    }
}

enum DownloadStatus: String, CaseIterable {
    case pending, downloading, paused, verifying, extracting, completed, failed, cancelled

    var displayName: String { rawValue.capitalized }

    var systemImage: String {
        switch self {
        case .pending: return "clock"
        case .downloading: return "arrow.down.circle"
        case .paused: return "pause.circle"
        case .verifying: return "checkmark.shield"
        case .extracting: return "archivebox"
        case .completed: return "checkmark.circle.fill"
        case .failed: return "exclamationmark.circle.fill"
        case .cancelled: return "xmark.circle.fill"
        }
    }

    var color: String {
        switch self {
        case .pending: return "gray"
        case .downloading: return "blue"
        case .paused: return "yellow"
        case .verifying: return "purple"
        case .extracting: return "teal"
        case .completed: return "green"
        case .failed: return "red"
        case .cancelled: return "orange"
        }
    }
}

// MARK: - History Entry

struct HistoryEntry: Codable, Identifiable {
    let id: String
    let url: String
    let filename: String
    let outputDir: String
    let status: String
    let bytesTotal: Int64?
    let sha256: String?
    let expectedSha256: String?
    let createdAt: UInt64
    let finishedAt: UInt64?
    let error: String?
    /// Nil from a kget older than 1.10.
    let linkSecretRemoved: Bool?

    enum CodingKeys: String, CodingKey {
        case id, url, filename, status, error, sha256
        case linkSecretRemoved = "link_secret_removed"
        case outputDir = "output_dir"
        case bytesTotal = "bytes_total"
        case expectedSha256 = "expected_sha256"
        case createdAt = "created_at"
        case finishedAt = "finished_at"
    }

    var createdAtDate: Date {
        Date(timeIntervalSince1970: TimeInterval(createdAt))
    }

    var bytesFormatted: String? {
        // One that failed before its size was known has 0.
        guard let bytes = bytesTotal, bytes > 0 || status == "completed" else { return nil }
        return Formatters.formatBytes(bytes)
    }

    var statusColor: Color {
        switch status {
        case "completed": return .green
        case "failed":    return .red
        case "cancelled": return .orange
        case "handed_off": return .blue
        default:          return .secondary
        }
    }

    var statusIcon: String {
        switch status {
        case "completed": return "checkmark.circle.fill"
        case "failed":    return "xmark.circle.fill"
        case "cancelled": return "minus.circle.fill"
        case "handed_off": return "arrow.up.forward.app"
        default:          return "clock"
        }
    }
}
