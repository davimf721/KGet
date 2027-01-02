//
//  DaemonQueue.swift
//  KGet
//
//  The download queue of the background daemon: JSON-RPC over its local
//  socket (protocol in src/daemon/protocol.rs). Only structured messages are
//  read; the daemon's messages are shown, never interpreted.
//

import Foundation

// MARK: - Connection

/// An error answered by the daemon, or by this client in its place.
struct DaemonError: Error, Equatable {
    /// Same codes as `daemon::protocol::codes`.
    static let internalError = -32603
    static let jobNotFound = -32001
    static let invalidState = -32002
    static let pathNotAllowed = -32003
    static let shuttingDown = -32006
    static let timeout = -32008
    static let linkSecretRemoved = -32009
    /// Made here: there is no connection, or it ended before the answer.
    static let disconnected = -1

    let code: Int
    let message: String
}

/// One connection to the daemon's socket. The callbacks run on the main
/// queue, where every method but `open` must be called.
final class DaemonConnection {
    typealias Reply = (Result<[String: Any], DaemonError>) -> Void

    /// A job event, from the moment `subscribe` is answered.
    var onEvent: (([String: Any]) -> Void)?
    /// The daemon went away (not called after `close`).
    var onClose: (() -> Void)?

    private let descriptor: Int32
    private let writes = DispatchQueue(label: "kget.daemon.writes")
    private var pending: [Int: Reply] = [:]
    private var nextId = 1
    private var closed = false

    /// The daemon's socket, where `DaemonPaths::resolve` puts it on macOS.
    static func socketPath(environment: [String: String] = ProcessInfo.processInfo.environment) -> String {
        var dir = configFolder(environment: environment)
        if let runtime = environment["KGET_RUNTIME_DIR"], !runtime.isEmpty { dir = runtime }
        return (dir as NSString).appendingPathComponent("daemon.sock")
    }

    /// Where kget keeps config.json on macOS.
    static func configFolder(environment: [String: String] = ProcessInfo.processInfo.environment) -> String {
        if let dir = environment["KGET_CONFIG_DIR"], !dir.isEmpty { return dir }
        return NSHomeDirectory() + "/Library/Application Support/kget"
    }

    /// Nil when nothing listens at `path`. May block: call it off the main queue.
    static func open(path: String) -> DaemonConnection? {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { return nil }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }

        let descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return nil }
        // Not inherited by the kget-bin processes the app starts.
        _ = fcntl(descriptor, F_SETFD, FD_CLOEXEC)
        // A write to a daemon that is gone fails instead of killing the app,
        // and one to a frozen daemon gives up.
        var on: Int32 = 1
        setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        var limit = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(descriptor, SOL_SOCKET, SO_SNDTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size))

        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard connected == 0 else {
            Darwin.close(descriptor)
            return nil
        }
        return DaemonConnection(descriptor: descriptor)
    }

    private init(descriptor: Int32) {
        self.descriptor = descriptor
        // Reads until the daemon closes the connection or `close` shuts it
        // down. The descriptor is freed in deinit, after both queues are done
        // with it, so its number is never reused under them.
        let thread = Thread { [weak self] in
            var buffer = Data()
            var chunk = [UInt8](repeating: 0, count: 64 * 1024)
            while true {
                let count = read(descriptor, &chunk, chunk.count)
                if count < 0 && errno == EINTR { continue }
                guard count > 0 else { break }
                buffer.append(contentsOf: chunk[0..<count])
                var messages: [[String: Any]] = []
                while let newline = buffer.firstIndex(of: 0x0A) {
                    let line = buffer[buffer.startIndex..<newline]
                    if let message = try? JSONSerialization.jsonObject(with: line) as? [String: Any] {
                        messages.append(message)
                    }
                    buffer.removeSubrange(buffer.startIndex...newline)
                }
                if !messages.isEmpty {
                    DispatchQueue.main.async { messages.forEach { self?.receive($0) } }
                }
            }
            DispatchQueue.main.async {
                guard let self, !self.closed else { return }
                self.close()
                self.onClose?()
            }
        }
        thread.name = "kget.daemon.reads"
        reader = thread
        thread.start()
    }

    private var reader: Thread?

    deinit {
        shutdown(descriptor, SHUT_RDWR)
        let descriptor = self.descriptor, reader = self.reader
        writes.async {
            while let reader, !reader.isFinished { usleep(1_000) }
            Darwin.close(descriptor)
        }
    }

    /// `reply` is always called once: with the answer, or with an error if
    /// the connection ends or nothing comes within `timeout`.
    func call(_ method: String, _ params: [String: Any] = [:], timeout: TimeInterval = 10, reply: @escaping Reply) {
        let id = nextId
        nextId += 1
        let request: [String: Any] = ["jsonrpc": "2.0", "id": id, "method": method, "params": params]
        guard !closed, var line = try? JSONSerialization.data(withJSONObject: request) else {
            reply(.failure(Self.gone))
            return
        }
        line.append(0x0A)
        pending[id] = reply
        let descriptor = self.descriptor
        // Holds self, so the descriptor stays open until the write is over.
        writes.async { [self] in
            var sent = 0
            while sent < line.count {
                let count = line.withUnsafeBytes { write(descriptor, $0.baseAddress! + sent, line.count - sent) }
                if count < 0 && errno == EINTR { continue }
                guard count > 0 else {
                    DispatchQueue.main.async { self.finish(id, .failure(Self.gone)) }
                    return
                }
                sent += count
            }
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + timeout) { [weak self] in
            self?.finish(id, .failure(DaemonError(code: DaemonError.timeout,
                                                  message: "The download queue is not answering.")))
        }
    }

    func close() {
        guard !closed else { return }
        closed = true
        shutdown(descriptor, SHUT_RDWR)
        pending.keys.sorted().forEach { finish($0, .failure(Self.gone)) }
    }

    private static let gone = DaemonError(code: DaemonError.disconnected,
                                          message: "The download queue is not running.")

    private func finish(_ id: Int, _ result: Result<[String: Any], DaemonError>) {
        pending.removeValue(forKey: id)?(result)
    }

    private func receive(_ message: [String: Any]) {
        guard !closed else { return }
        if message["method"] as? String == "job.event" {
            if let event = message["params"] as? [String: Any] { onEvent?(event) }
            return
        }
        guard let id = (message["id"] as? NSNumber)?.intValue else { return }
        if let error = message["error"] as? [String: Any] {
            finish(id, .failure(DaemonError(
                code: (error["code"] as? NSNumber)?.intValue ?? DaemonError.internalError,
                message: error["message"] as? String ?? "The download queue reported an error.")))
        } else {
            finish(id, .success(message["result"] as? [String: Any] ?? [:]))
        }
    }
}

// MARK: - Queue

/// Keeps the app connected to the daemon: starts it when the app opens,
/// follows its events, and connects again when it comes back. Main queue only.
final class DaemonQueue {
    enum State: Equatable {
        case off            // `start` was not called (unit tests, previews)
        case connecting
        case connected
        /// What happened and how to fix it, for the person using the app.
        case unavailable(String)
    }

    /// The version of src/daemon/protocol.rs this app speaks.
    static let protocolVersion = 1

    private(set) var state: State = .off {
        didSet { if state != oldValue { onState?(state) } }
    }
    var onState: ((State) -> Void)?
    /// Every job of the daemon, oldest first; sent on each connection.
    var onJobs: (([[String: Any]]) -> Void)?
    var onEvent: (([String: Any]) -> Void)?

    /// The kget binary and the environment it runs with.
    var launch: () -> (binary: String?, environment: [String: String]) = { (nil, [:]) }
    /// Time between attempts to find the daemon again.
    var retryInterval: TimeInterval = 3
    var replyTimeout: TimeInterval = 10

    /// The only folder the connected daemon saves in; nil if it takes any.
    private(set) var folder: String?
    /// The connected daemon downloads torrents itself.
    private(set) var hasTorrent = false
    /// The connected daemon can download a completed job again.
    private(set) var hasRepeat = false
    private(set) var version = ""
    /// Something runs, but the app cannot use it.
    private(set) var isStuck = false
    /// When the daemon the app started last was launched, until it answers.
    private var launchedAt: Date?
    /// The app started this process.
    var onOwnProcess: ((String) -> Void)?
    /// Which daemon process answered last.
    private(set) var process: String?
    /// The connection is to another daemon process than the one before.
    var onNewProcess: (() -> Void)?

    private var connection: DaemonConnection?
    /// Events that came before the list, which may be older than them.
    private var early: [[String: Any]] = []
    private var starting = false
    /// Changes on `disconnect`: what an earlier attempt finds is ignored.
    private var attempt = 0

    /// Connects, starting the daemon if none is running.
    func start() {
        guard state != .connected, !starting else { return }
        state = .connecting
        starting = true
        connect { [weak self] found in
            guard let self else { return }
            if found { self.starting = false } else { self.launchDaemon() }
        }
    }

    /// Leaves the daemon running, with its downloads.
    func disconnect() {
        state = .off
        starting = false
        attempt += 1
        connection?.close()
        connection = nil
    }

    func call(_ method: String, _ params: [String: Any], reply: @escaping DaemonConnection.Reply) {
        guard let connection, state == .connected else {
            reply(.failure(DaemonError(code: DaemonError.disconnected,
                                       message: "The download queue is not running.")))
            return
        }
        connection.call(method, params, timeout: replyTimeout, reply: reply)
    }

    /// `kget daemon` returns once the daemon answers, or says on stderr why
    /// it does not.
    private func launchDaemon() {
        var (binary, environment) = launch()
        guard let binary else {
            starting = false
            fail("KGet's download engine (kget-bin) is missing. Install KGet again.")
            return
        }
        // The app speaks to the socket only.
        environment.removeValue(forKey: "KGET_DAEMON_TRANSPORT")
        // It would win over `ytdlp_path`, and a change in Settings with it.
        environment.removeValue(forKey: "KGET_YTDLP_PATH")
        let attempt = attempt
        let now = Date()
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let process = Process()
            process.executableURL = URL(fileURLWithPath: binary)
            process.arguments = ["daemon"]
            process.environment = environment
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = FileHandle.nullDevice
            let errors = Pipe()
            process.standardError = errors
            var reason: String?
            do {
                try process.run()
                let output = errors.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                if process.terminationStatus != 0 {
                    reason = String(decoding: output, as: UTF8.self)
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                }
            } catch {
                reason = error.localizedDescription
            }
            DispatchQueue.main.async {
                guard let self, self.attempt == attempt else { return }
                self.starting = false
                guard self.state == .connecting else { return }
                if let reason {
                    self.fail("The download queue did not start. \(reason)")
                } else {
                    self.launchedAt = now
                    self.connect { [weak self] found in
                        if !found { self?.fail("The download queue stopped right after starting. Try again.") }
                    }
                }
            }
        }
    }

    /// `done` tells whether something listens on the socket; what comes of
    /// it (also a daemon that does not answer) goes to `state`.
    private func connect(_ done: @escaping (Bool) -> Void) {
        let path = DaemonConnection.socketPath(), attempt = attempt
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let connection = DaemonConnection.open(path: path)
            DispatchQueue.main.async {
                guard let self, self.attempt == attempt else { connection?.close(); return }
                if let connection { self.greet(connection) }
                done(connection != nil)
            }
        }
    }

    /// Checks the protocol, then subscribes before listing, so no change
    /// falls between the two.
    private func greet(_ connection: DaemonConnection) {
        guard self.connection == nil else { return connection.close() } // two attempts at once
        self.connection = connection
        early = []
        connection.onClose = { [weak self] in
            self?.fail("The download queue stopped. Its downloads are saved and go on when it starts again.")
        }
        connection.onEvent = { [weak self] event in
            guard let self else { return }
            if self.state == .connected { self.onEvent?(event) } else { self.early.append(event) }
        }
        connection.call("version", timeout: replyTimeout) { [weak self, weak connection] result in
            guard let self, let connection, self.connection === connection else { return }
            switch result {
            case .failure(let error): self.refuse(error)
            case .success(let version):
                guard (version["protocol"] as? NSNumber)?.intValue == Self.protocolVersion else {
                    self.fail("The download queue was started by another version of KGet. "
                        + "Run \"kget daemon stop\" in Terminal, then start it here.", stuck: true)
                    return
                }
                self.folder = version["allow_outside_download_dir"] as? Bool == true
                    ? nil : version["download_dir"] as? String
                self.hasTorrent = version["torrent_native"] as? Bool ?? false
                self.hasRepeat = (version["methods"] as? [String])?.contains("repeat") ?? false
                let process = "\(version["pid"] ?? "") \(version["started_at"] ?? "")"
                if let last = self.process, last != process { self.onNewProcess?() }
                self.process = process
                self.version = version["kget"] as? String ?? ""
                // `kget daemon` also ends well when another program was faster.
                if let launched = self.launchedAt, let start = (version["started_at"] as? NSNumber)?.doubleValue,
                   start >= launched.timeIntervalSince1970.rounded(.down) {
                    self.onOwnProcess?(process)
                }
                self.launchedAt = nil
                connection.call("subscribe", ["progress": true], timeout: self.replyTimeout) { [weak self] result in
                    if case .failure(let error) = result { self?.refuse(error) }
                }
                connection.call("list", timeout: self.replyTimeout) { [weak self, weak connection] result in
                    guard let self, let connection, self.connection === connection else { return }
                    switch result {
                    case .failure(let error): self.refuse(error)
                    case .success(let list):
                        self.state = .connected
                        self.onJobs?(list["jobs"] as? [[String: Any]] ?? [])
                        // Events come in order, so the last ones win.
                        let early = self.early
                        self.early = []
                        early.forEach { self.onEvent?($0) }
                    }
                }
            }
        }
    }

    private func refuse(_ error: DaemonError) {
        guard connection != nil else { return }
        fail(error.code == DaemonError.timeout
            ? "The download queue is not answering. Quit \"kget-bin\" in Activity Monitor, then start it again."
            : error.message, stuck: true)
    }

    /// Shows the problem and keeps looking for a daemon, without starting
    /// one: it may have been stopped on purpose.
    private func fail(_ message: String, stuck: Bool = false) {
        guard state != .off else { return }
        isStuck = stuck
        launchedAt = nil // the next to answer may be another program's
        let old = connection
        connection = nil
        state = .unavailable(message)
        old?.close()
        lookAgain()
    }

    private var looking = false

    private func lookAgain() {
        guard !looking else { return }
        looking = true
        DispatchQueue.main.asyncAfter(deadline: .now() + retryInterval) { [weak self] in
            guard let self else { return }
            self.looking = false
            guard case .unavailable = self.state else { return }
            self.connect { [weak self] found in
                if !found { self?.lookAgain() }
            }
        }
    }
}

// MARK: - Jobs in the app's list

extension DownloadManager {
    /// Shows the daemon's queue in the app and follows it. The settings go
    /// first: a daemon reads its folder only when it starts.
    func startQueue() {
        // New downloads wait for the queue from now on.
        if queueState != .connected { queueState = .connecting }
        syncSharedSettings { [weak self] in self?.queue.start() }
    }

    func connectQueueCallbacks() {
        queue.launch = { [weak self] in (self?.kgetBinaryPath(), self?.buildEnvironment() ?? [:]) }
        queue.onState = { [weak self] state in
            guard let self else { return }
            self.queueState = state
            self.queueDaemon = state == .connected
                ? QueueDaemon(version: self.queue.version, process: self.queue.process ?? "") : nil
            self.sendWaiting()
            guard case .unavailable = state else { return }
            // Nothing is running in a daemon that is gone.
            self.queueRemovals.removeAll()
            for index in self.downloads.indices
            where self.downloads[index].queueJobId != nil && self.downloads[index].isInFlight
                && self.downloads[index].status != .paused {
                self.downloads[index].status = .pending
                self.downloads[index].speed = ""
                self.downloads[index].eta = ""
            }
        }
        // It read config.json when it started.
        queue.onNewProcess = { [weak self] in
            guard let self else { return }
            self.settingNotices = self.settingNotices.filter { !$0.value.canRestart }
            self.queueLacksTorrent = false
        }
        queue.onOwnProcess = { [weak self] process in self?.queueWasStarted(process) }
        queue.onJobs = { [weak self] jobs in
            self?.replaceQueue(with: jobs)
            self?.queueAnswered()
        }
        queue.onEvent = { [weak self] event in self?.handleQueueEvent(event) }
    }

    /// Downloads running now, here or in the daemon (menu bar icon).
    var runningCount: Int {
        downloads.filter { [.downloading, .verifying, .extracting].contains($0.status) }.count
    }

    // MARK: Actions

    /// Sends `method` for a job. The row changes with the daemon's events, not
    /// with the answer, which may be older than an event that came before it.
    func queueAction(_ method: String, _ job: UInt64, done: (([String: Any]) -> Void)? = nil) {
        queueError = nil
        queue.call(method, ["id": job]) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snapshot): done?(snapshot)
            case .failure(let error): self.queueActionFailed(job, error)
            }
        }
    }

    private func queueActionFailed(_ job: UInt64, _ error: DaemonError) {
        switch error.code {
        case DaemonError.jobNotFound: dropJob(job)
        // It changed state meanwhile: show the current one.
        case DaemonError.invalidState: refreshJob(job)
        default:
            queueRemovals.removeValue(forKey: job)
            queueError = error.message
        }
    }

    /// Whether downloading again replaces the file of the first download,
    /// once the new one is complete. False saves it beside, as "name (1)".
    static let repeatReplacesFile = true

    /// A daemon older than this app may not know how to. Not while the same
    /// link is downloading: two running jobs do not share a file, so the
    /// daemon would save this one as "name (1)" instead of replacing.
    func canRepeat(_ download: Download) -> Bool {
        download.isRepeatable && queueState == .connected && queue.hasRepeat && !downloads.contains {
            ($0.isInFlight || $0.queueJobId.map(repeatingJobs.contains) ?? false)
                // Two links may differ only in what *** stands for.
                && ($0.url == download.url && !$0.url.contains("***") || $0.fullFilePath == download.fullFilePath)
        }
    }

    /// Only a single file is replaced: a video, torrent or model already in
    /// the folder may be kept.
    static func repeatTitle(_ download: Download) -> String {
        repeatReplacesFile && download.isSingleFile ? "Download Again and Replace File" : "Download Again"
    }

    /// After a repeat, the first download and the new one have the same file.
    func sharesFile(_ download: Download) -> Bool {
        downloads.contains {
            $0.id != download.id && $0.status == .completed && $0.fullFilePath == download.fullFilePath
        }
    }

    /// Downloads a completed job again, as a new one: its row comes with the
    /// daemon's events. The daemon does it, because only it has the user and
    /// password of the link.
    func repeatDownload(_ download: Download) {
        guard let job = download.queueJobId, canRepeat(download) else { return }
        guard !download.linkSecretRemoved else { return needsLinkFor = download.filename }
        repeatingJobs.insert(job)
        queueError = nil
        queue.call("repeat", ["id": job, "replace": Self.repeatReplacesFile]) { [weak self] result in
            guard let self else { return }
            self.repeatingJobs.remove(job)
            let error: DaemonError
            switch result {
            case .success(let snapshot):
                // Now, not with its events: the row blocks another click.
                if let id = Self.jobId(snapshot), !self.downloads.contains(where: { $0.queueJobId == id }) {
                    self.showJob(snapshot)
                }
                return
            case .failure(let failure): error = failure
            }
            if error.code == DaemonError.linkSecretRemoved {
                self.needsLinkFor = download.filename
            } else if error.code == DaemonError.pathNotAllowed {
                self.queueError = "“\(download.filename)” was not downloaded again, because the download queue "
                    + "cannot save where the first one is. (\(error.message))"
            } else {
                self.queueActionFailed(job, error)
            }
        }
    }

    /// Removes a job from the daemon's queue. The daemon only forgets jobs
    /// that stopped, so a running one is cancelled first and removed when
    /// its final state arrives.
    func removeJob(_ job: UInt64, status: DownloadStatus, deleteFile: Bool) {
        if [.pending, .downloading, .verifying, .extracting].contains(status) {
            queueRemovals[job] = deleteFile
            queueAction("cancel", job)
            return
        }
        queueRemovals.removeValue(forKey: job)
        queueAction("remove", job) { [weak self] snapshot in
            self?.dropJob(job)
            if deleteFile { self?.tellFileStayed(Self.deleteSavedFile(of: snapshot)) }
        }
    }

    /// Deletes only a file the daemon says this job created: a job may end
    /// with a file that was already there, and its `path` may be a folder
    /// with other things in it (torrents, models). Returns what to tell the
    /// person when something was left in place. `stoppedVideo`: its row is a
    /// video, paused or cancelled; only a live stream has a file by then.
    /// A stopped job of the queue keeps its recording.
    static func deleteSavedFile(of snapshot: [String: Any], stoppedVideo: Bool = false) -> String? {
        guard let state = snapshot["state"] as? String, let path = snapshot["path"] as? String,
              let type = try? FileManager.default.attributesOfItem(atPath: path)[.type] as? FileAttributeType
        else { return nil }
        let name = (path as NSString).lastPathComponent, kept = snapshot["kept_existing"] as? Bool
        let recording = "“\(name)” was not deleted, because it is the recording of a live stream that was stopped. "
            + "You can delete it in Finder."
        guard state == "completed" else {
            let stopped = ["paused", "cancelled"].contains(state) && snapshot["protocol"] as? String == "video"
            return stopped && kept != true && type == .typeRegular ? recording : nil
        }
        guard kept == false, type == .typeRegular else {
            if stoppedVideo, kept == nil, type == .typeRegular { return recording }
            return "“\(name)” was not deleted, because it may not come only from this download. You can delete it in Finder."
        }
        do {
            try FileManager.default.removeItem(atPath: path)
            return nil
        } catch { return error.localizedDescription }
    }

    // MARK: From the daemon

    private func replaceQueue(with jobs: [[String: Any]]) {
        let ids = Set(jobs.compactMap(Self.jobId))
        downloads.removeAll { $0.queueJobId.map { !ids.contains($0) } ?? false }
        jobs.forEach(showJob)
        settleUnknown(with: jobs)
    }

    static func jobId(_ object: [String: Any]) -> UInt64? {
        (object["id"] as? NSNumber)?.uint64Value
    }

    private func dropJob(_ job: UInt64) {
        queueRemovals.removeValue(forKey: job)
        queueRevisions.removeValue(forKey: job)
        downloads.removeAll { $0.queueJobId == job }
    }

    func refreshJob(_ job: UInt64, then done: @escaping () -> Void = {}) {
        let revision = queueRevisions[job]
        queue.call("get", ["id": job]) { [weak self] result in
            guard let self else { return }
            switch result {
            case .success(let snapshot):
                // The job changed after this answer was made: ask again.
                if self.queueRevisions[job] != revision { return self.refreshJob(job, then: done) }
                self.showJob(snapshot)
                done()
            case .failure(let error) where error.code == DaemonError.jobNotFound: self.dropJob(job)
            case .failure: break // the connection's own error is shown
            }
        }
    }

    private func queueJobCompleted(_ job: UInt64) {
        guard let row = downloads.first(where: { $0.queueJobId == job && $0.status == .completed }) else { return }
        if row.isISO && verifyISOIntegrity && row.sha256Checksum == nil {
            verifyISOChecksum(row)
        } else {
            sendNotification(title: "Download Complete", body: row.filename)
        }
    }

    /// Adds or updates the row of a job; new ones go on top.
    func showJob(_ snapshot: [String: Any]) {
        guard let id = Self.jobId(snapshot),
              let job = snapshot["job"] as? [String: Any],
              let url = job["url"] as? String,
              let state = snapshot["state"] as? String else { return }

        if confirmUnknown(snapshot) { return }
        var index = downloads.firstIndex { $0.queueJobId == id }
        // Turning the hiding of secrets on or off changes the link of a job.
        if let found = index, !Self.sameLink(downloads[found].url, url), !Self.sameLink(url, downloads[found].url) {
            // The daemon's database was replaced: the number is another job's.
            downloads.remove(at: found)
            index = nil
        }
        let saved = snapshot["path"] as? String
        let output = saved ?? job["output"] as? String ?? ""
        let isTorrent = snapshot["protocol"] as? String == "torrent"
        // The output of a torrent is the folder it goes to.
        let folder = isTorrent && saved == nil ? output : (output as NSString).deletingLastPathComponent
        var row = index.map { downloads[$0] } ?? Download(
            id: UUID(), url: url, outputPath: folder,
            fullFilePath: isTorrent && saved == nil
                ? (folder as NSString).appendingPathComponent(FilenameExtractor.extract(from: url)) : output,
            status: .pending, progress: 0, speed: "", eta: "",
            isISO: output.lowercased().hasSuffix(".iso"),
            isTorrent: isTorrent,
            isAdvanced: job["advanced"] as? Bool ?? false)
        row.queueJobId = id
        row.url = url
        row.linkSecretRemoved = snapshot["link_secret_removed"] as? Bool ?? false
        row.isSingleFile = ["http", "ftp", "sftp", "webdav"].contains(snapshot["protocol"] as? String)
        row.handedOff = snapshot["handed_off"] as? Bool ?? false
        row.isVideo = snapshot["protocol"] as? String == "video"
        if saved == nil { row.forgetSavedFile() }
        if let saved {
            row.fullFilePath = saved
            row.showsSavedFile = true
            row.showsRecording(kept: snapshot["kept_existing"])
        } else if row.isSingleFile, !output.isEmpty {
            row.fullFilePath = output // may be "file (1).zip"
        }
        row.scheduledAt = (snapshot["scheduled_at"] as? NSNumber)
            .map { Date(timeIntervalSince1970: $0.doubleValue) }
        if var progress = snapshot["progress"] as? [String: Any] {
            // Same fields as a `progress` event; speed only means something
            // while the job runs.
            if state != "running" {
                progress["speed_bps"] = nil
                progress["eta_secs"] = nil
            }
            row.progress = 0
            Self.apply(KEvent(event: "progress", raw: progress), to: &row)
        }
        Self.setState(state, error: snapshot["error"] as? String, of: &row)
        if let index { downloads[index] = row } else { downloads.insert(row, at: 0) }
        if let deleteFile = queueRemovals[id], !row.isInFlight || row.status == .paused {
            removeJob(id, status: row.status, deleteFile: deleteFile)
        }
    }

    private static func setState(_ state: String, error: String?, of row: inout Download) {
        switch state {
        case "queued": row.status = .pending
        // `extracting` comes from a phase event; the job is still running.
        case "running": if row.status != .extracting { row.status = .downloading }
        case "verifying": row.status = .verifying
        case "paused": row.status = .paused
        case "cancelled": row.status = .cancelled
        case "completed": row.status = .completed
        case "failed": row.status = .failed
        default: return // a state newer than this app
        }
        row.error = row.status == .failed ? error ?? row.error : nil
        if row.status == .completed { row.progress = 100 }
        if row.status != .downloading {
            row.speed = ""
            row.eta = ""
        }
    }

    private func handleQueueEvent(_ event: [String: Any]) {
        guard let id = Self.jobId(event) else { return }
        if event["type"] as? String == "state" { queueRevisions[id, default: 0] += 1 }
        guard let index = downloads.firstIndex(where: { $0.queueJobId == id }) else {
            // Added by another program: `kget queue add`, the extension...
            guard event["type"] as? String != "removed" else { return }
            // Or one just sent from here, whose answer is on its way.
            if unconfirmed.values.contains(where: { $0.step == .sent }) { unknownJobs.insert(id) } else { refreshJob(id) }
            return
        }
        switch event["type"] as? String {
        case "state":
            guard let state = event["state"] as? String else { return }
            let before = downloads[index].status
            Self.setState(state, error: event["error"] as? String, of: &downloads[index])
            let row = downloads[index]
            guard ["paused", "cancelled", "completed", "failed"].contains(state) else { return }
            if let deleteFile = queueRemovals[id] {
                removeJob(id, status: row.status, deleteFile: deleteFile)
                return
            }
            refreshJob(id) { [weak self] in // where the file was saved
                guard row.status == .completed && before != .completed else { return }
                self?.queueJobCompleted(id)
            }
        case "download":
            guard let raw = event["event"] as? [String: Any], let name = raw["event"] as? String else { return }
            var row = downloads[index]
            if name == "started" {
                row.progress = 0 // a retry may start over
                // As it starts, it gets another file name if its own is taken.
                if row.isSingleFile, let output = raw["output"] as? String, !output.isEmpty, !output.hasSuffix("/") {
                    row.fullFilePath = output
                }
            }
            // A failure comes with the job's state; before that, it is an
            // attempt the engine may repeat.
            let event = KEvent(event: name, raw: raw)
            if name == "error" { row.noteFileInUse(event) } else { Self.apply(event, to: &row) }
            downloads[index] = row
        case "removed":
            dropJob(id)
        default:
            break
        }
    }
}
