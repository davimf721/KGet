//
//  QueueDownloads.swift
//  KGet
//
//  New downloads go to the daemon's queue. The app runs them itself, as it
//  did before, only when the daemon cannot take them, and says so.
//

import AppKit

/// A download the daemon has not confirmed yet.
struct UnconfirmedDownload {
    enum Step {
        case waiting // not sent
        case sent
        /// Sent, but no answer came: the daemon may have it or not. Sending
        /// it again right away could download it twice.
        case unknown
    }

    var step = Step.waiting
    let params: [String: Any]
    /// The newest job known when it was sent; this one has a higher number.
    var after: UInt64 = 0
    /// Deleted with its file before the answer.
    var deletesFile = false
    /// One of many: it does not run in the app, which would start a process
    /// for each.
    var onlyInQueue = false
}

extension DownloadManager {
    // MARK: Quitting

    /// Quitting without a question (see Quitting.swift), for an update or a
    /// logout: the daemon goes on with the queue. Downloads it did
    /// not take yet, because it is starting or they are many, get as long as
    /// it needs, unless it takes none for `limit` seconds. `reply` runs if the answer is `.terminateLater`.
    /// `stopsOwn`: also stops the app's own downloads, which come back paused.
    func queueAtQuit(limit: TimeInterval = 10, stopsOwn: Bool = false, defaults: UserDefaults = .standard,
                     reply: @escaping () -> Void) -> NSApplication.TerminateReply {
        guard !unconfirmed.isEmpty || (stopsOwn && !ownUnfinished.isEmpty) else { return .terminateNow }
        var left = stopsOwn ? 2 : 1
        let done = { left -= 1; if left == 0 { reply() } }
        // First: it saves the list at once, and the system may not wait long.
        if stopsOwn { stopOwn(goOnLater: false, keepsSecrets: false, defaults: defaults, done: done) }
        waitForQueue(limit: limit, then: done)
        return .terminateLater
    }

    private func waitForQueue(limit: TimeInterval, then done: @escaping () -> Void) {
        var left = unconfirmed.count, deadline = Date().addingTimeInterval(limit)
        // While the app waits to quit, only this run loop mode is served.
        let timer = Timer(timeInterval: 0.05, repeats: true) { [weak self] timer in
            if let now = self?.unconfirmed.count, now < left {
                left = now
                deadline = Date().addingTimeInterval(limit)
            }
            guard let self, !self.unconfirmed.isEmpty, Date() < deadline else {
                timer.invalidate()
                return done()
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        RunLoop.main.add(timer, forMode: .modalPanel)
    }

    // MARK: Sending

    /// The parameters of the daemon's `submit` (src/daemon/protocol.rs).
    func submitParams(for download: Download) -> [String: Any] {
        var params: [String: Any] = ["url": download.url, "dir": download.outputPath]
        if isVideoURL(download.url) {
            params["protocol"] = "video"
            params["quality"] = videoQuality
            return params
        }
        if download.isAdvanced && !isWebDAVURL(download.url) { params["advanced"] = true }
        if let sha256 = download.expectedSHA256 { params["sha256"] = sha256 }
        if autoExtract && isArchiveFilename(download.filename) { params["extract"] = true }
        return params
    }

    /// Main queue only; the rows are already in the list.
    func submit(_ rows: [Download], onlyInQueue: Bool = false) {
        for row in rows {
            unconfirmed[row.id] = UnconfirmedDownload(params: submitParams(for: row), onlyInQueue: onlyInQueue)
        }
        sendWaiting()
    }

    /// Sends what is waiting, or runs it here if there is no queue. Called
    /// again on every change of the queue's state.
    func sendWaiting() {
        guard !restartingQueue, queueState != .connecting else { return }
        // A few at a time, so none waits too long for its answer.
        var free = Self.maxSent - unconfirmed.values.filter { $0.step == .sent }.count
        let last = downloads.compactMap(\.queueJobId).max() ?? 0
        var refused = Set<UUID>()
        defer { failUnqueued(refused, "The download queue could not take it.") }
        for row in downloads.reversed() where unconfirmed[row.id]?.step == .waiting {
            guard row.status == .pending else { // cancelled meanwhile
                unconfirmed[row.id] = nil
                continue
            }
            let needsTorrent = row.isTorrent && !queue.hasTorrent
            if unconfirmed[row.id]?.onlyInQueue == true, queueState != .connected || needsTorrent {
                refused.insert(row.id)
                if queueState == .connected { queueLacksTorrent = true }
                continue
            }
            guard queueState == .connected else {
                runHere(row.id) // the notice of the queue's state says why
                continue
            }
            if needsTorrent {
                queueLacksTorrent = true
                runHere(row.id)
                continue
            }
            guard free > 0 else { break }
            free -= 1
            unconfirmed[row.id]?.step = .sent
            unconfirmed[row.id]?.after = last
            queue.call("submit", unconfirmed[row.id]!.params) { [weak self] in self?.submitted(row.id, $0) }
        }
    }

    private static let maxSent = 50

    private func submitted(_ row: UUID, _ result: Result<[String: Any], DaemonError>) {
        defer {
            // Not on every answer: each call goes through the whole list.
            if !unknownJobs.isEmpty, !unconfirmed.values.contains(where: { $0.step == .sent }) {
                let known = Set(downloads.compactMap(\.queueJobId)), others = unknownJobs.subtracting(known)
                unknownJobs = []
                others.sorted().forEach { refreshJob($0) }
            }
            if queueState == .connected, unconfirmed.values.contains(where: { $0.step == .waiting }),
               unconfirmed.values.filter({ $0.step == .sent }).count <= Self.maxSent / 2 { sendWaiting() }
        }
        guard unconfirmed[row]?.step == .sent else { return }
        switch result {
        case .success(let snapshot):
            confirm(row, snapshot)
        case .failure(let error) where error.code == DaemonError.pathNotAllowed:
            let place = "“\(queue.folder ?? "another folder")”"
            if unconfirmed[row]?.onlyInQueue == true {
                return failUnqueued([row], "The download queue saves only in \(place).")
            }
            let name = downloads.first { $0.id == row }?.filename ?? ""
            runHere(row, because: "“\(name)” runs in the app, because the download queue saves only in "
                + "\(place).")
        case .failure(let error) where [DaemonError.timeout, DaemonError.disconnected, DaemonError.shuttingDown]
            .contains(error.code):
            unconfirmed[row]?.step = .unknown
            // Answered after what was sent before it, so its list is complete.
            queue.call("list", [:]) { [weak self] in
                if case .success(let list) = $0 { self?.settleUnknown(with: list["jobs"] as? [[String: Any]] ?? []) }
            }
        case .failure(let error):
            unconfirmed[row] = nil
            guard let index = downloads.firstIndex(where: { $0.id == row }) else { return }
            downloads[index].status = .failed
            downloads[index].error = error.message
        }
    }

    /// The daemon has the download as a job: from now on its row is the job's.
    private func confirm(_ row: UUID, _ snapshot: [String: Any]) {
        let sent = unconfirmed.removeValue(forKey: row)
        guard let job = Self.jobId(snapshot) else { return }
        let index = downloads.firstIndex { $0.id == row }
        guard let index, downloads[index].status != .cancelled else {
            // Cancelled or deleted here before the answer.
            let isActive = ["queued", "running", "verifying"].contains(snapshot["state"] as? String)
            if index == nil {
                removeJob(job, status: isActive ? .pending : .cancelled, deleteFile: sent?.deletesFile ?? false)
            } else if isActive {
                queueAction("cancel", job)
            }
            return
        }
        // An event may have come first and made a row of its own.
        let other = downloads.firstIndex { $0.queueJobId == job }
        // Once: every change copies the list, which may be long.
        var download = downloads[index]
        download.queueJobId = job
        // The daemon gives links without user and password.
        if let url = (snapshot["job"] as? [String: Any])?["url"] as? String {
            download.wholeURL = download.url
            download.url = url
        }
        downloads[index] = download
        if let other { downloads.remove(at: other) }
        showJob(snapshot)
        // The first change is "queued", which the snapshot already has.
        if queueRevisions[job, default: 0] > 1 { refreshJob(job) }
    }

    /// Looks for the downloads without an answer among all the daemon's
    /// jobs; the ones it does not have are sent again.
    func settleUnknown(with jobs: [[String: Any]]) {
        jobs.forEach { confirmUnknown($0) }
        for row in unconfirmed.keys where unconfirmed[row]?.step == .unknown {
            // A deleted one has no row, and the daemon does not have it.
            if downloads.contains(where: { $0.id == row }) { unconfirmed[row]?.step = .waiting } else { unconfirmed[row] = nil }
        }
        sendWaiting()
    }

    /// Whether `snapshot` is one of the downloads without an answer, also if
    /// its row was deleted meanwhile.
    @discardableResult
    func confirmUnknown(_ snapshot: [String: Any]) -> Bool {
        guard unconfirmed.values.contains(where: { $0.step == .unknown }),
              let id = Self.jobId(snapshot), !downloads.contains(where: { $0.queueJobId == id }),
              let row = unconfirmed.first(where: { _, sent in
                  sent.step == .unknown && id > sent.after && Self.isJob(snapshot, from: sent.params)
              })?.key else { return false }
        confirm(row, snapshot)
        return true
    }

    /// Whether the job does what `params` asked for. Another program may add
    /// the same link without the checksum, or to another folder.
    static func isJob(_ snapshot: [String: Any], from params: [String: Any]) -> Bool {
        guard let job = snapshot["job"] as? [String: Any], let url = job["url"] as? String,
              let sent = params["url"] as? String, sameLink(sent, url),
              let output = job["output"] as? String, let dir = params["dir"] as? String else { return false }
        func text(_ key: String) -> [String?] { [params[key] as? String, job[key] as? String].map { $0?.lowercased() } }
        func flag(_ key: String) -> [Bool] { [params[key], job[key]].map { $0 as? Bool ?? false } }
        let checksum = text("sha256"), kind = text("protocol"), quality = text("quality")
        // `output` is the file, or the folder of a torrent or video.
        let folders = [output, (output as NSString).deletingLastPathComponent]
        return checksum[0] == checksum[1] && kind[0] == kind[1]
            && (quality[0] == nil || quality[0] == quality[1])
            && flag("advanced")[0] == flag("advanced")[1] && flag("extract")[0] == flag("extract")[1]
            && folders.contains { isInside($0, dir) && isInside(dir, $0) }
    }

    /// The daemon's links have no user or password, and are then written in
    /// the standard form: `http://HOST:80` becomes `http://host/`. Secrets in
    /// the query are ***.
    static func sameLink(_ sent: String, _ job: String) -> Bool {
        isSurelySameLink(sent, job) || LinkSecrets.matches(bare(sent, decoded: false), shown: bare(job, decoded: false))
    }

    /// Not when only the *** in `job` could tell: another secret may be
    /// another file.
    static func isSurelySameLink(_ sent: String, _ job: String) -> Bool {
        sent == job || bare(sent) == bare(job)
    }

    /// Only to compare. By hand, because macOS 13 does not read a link with a
    /// space or a bracket.
    private static func bare(_ link: String, decoded: Bool = true) -> String {
        guard let scheme = link.range(of: "://") else { return link }
        let start = link[..<scheme.lowerBound].lowercased(), rest = link[scheme.upperBound...]
        let end = rest.firstIndex { "/?#".contains($0) } ?? rest.endIndex
        var host = rest[..<end].split(separator: "@", omittingEmptySubsequences: false).last.map { $0.lowercased() } ?? ""
        if let port = ["http": ":80", "https": ":443", "ftp": ":21"][start], host.hasSuffix(port) {
            host.removeLast(port.count)
        }
        if let name = URL(string: "http://\(host)")?.host, name.contains("xn--") || !host.allSatisfy(\.isASCII) {
            host = host.replacingOccurrences(of: host.split(separator: ":").first.map(String.init) ?? host, with: name)
        }
        var path = String(rest[end...])
        if !path.hasPrefix("/") { path = "/" + path }
        return "\(start)://\(host)\(decoded ? path.removingPercentEncoding ?? path : path)"
    }

    // MARK: Without the queue

    /// For downloads that do not run in the app. The list changes once:
    /// every change copies it and draws it again.
    private func failUnqueued(_ rows: Set<UUID>, _ reason: String) {
        guard !rows.isEmpty else { return }
        rows.forEach { unconfirmed[$0] = nil }
        var list = downloads
        for index in list.indices where rows.contains(list[index].id) && list[index].status == .pending {
            list[index].status = .failed
            list[index].error = reason
        }
        downloads = list
    }

    private func runHere(_ row: UUID, because reason: String? = nil) {
        unconfirmed[row] = nil
        guard let index = downloads.firstIndex(where: { $0.id == row }), downloads[index].status == .pending else { return }
        let download = downloads[index]
        if let reason { queueError = reason }
        executeDownload(download, advanced: download.isAdvanced)
    }
}
