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
}

extension DownloadManager {
    // MARK: Quitting

    /// Closing the window never touches the downloads. This is only for
    /// quitting (Cmd+Q): the daemon goes on with the queue.
    func queueAtQuit() -> NSApplication.TerminateReply {
        .terminateNow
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

    /// Main queue only; the row is already in the list.
    func submit(_ download: Download) {
        unconfirmed[download.id] = UnconfirmedDownload(params: submitParams(for: download))
        sendWaiting()
    }

    /// Sends what is waiting, or runs it here if there is no queue. Called
    /// again on every change of the queue's state.
    func sendWaiting() {
        guard !restartingQueue, queueState != .connecting else { return }
        for row in downloads.reversed() where unconfirmed[row.id]?.step == .waiting {
            guard row.status == .pending else { // cancelled meanwhile
                unconfirmed[row.id] = nil
                continue
            }
            guard queueState == .connected else {
                runHere(row.id) // the notice of the queue's state says why
                continue
            }
            if row.isTorrent && !queue.hasTorrent {
                queueLacksTorrent = true
                runHere(row.id)
                continue
            }
            unconfirmed[row.id]?.step = .sent
            unconfirmed[row.id]?.after = downloads.compactMap(\.queueJobId).max() ?? 0
            queue.call("submit", unconfirmed[row.id]!.params) { [weak self] in self?.submitted(row.id, $0) }
        }
    }

    private func submitted(_ row: UUID, _ result: Result<[String: Any], DaemonError>) {
        guard unconfirmed[row]?.step == .sent else { return }
        switch result {
        case .success(let snapshot):
            confirm(row, snapshot)
        case .failure(let error) where error.code == DaemonError.pathNotAllowed:
            let name = downloads.first { $0.id == row }?.filename ?? ""
            runHere(row, because: "“\(name)” runs in the app, because the download queue saves only in "
                + "“\(queue.folder ?? "another folder")”.")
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
        unconfirmed[row] = nil
        guard let job = Self.jobId(snapshot) else { return }
        let index = downloads.firstIndex { $0.id == row }
        guard let index, downloads[index].status != .cancelled else {
            // Cancelled or deleted here before the answer.
            if index == nil { removeJob(job, status: .pending, deleteFile: false) } else { queueAction("cancel", job) }
            return
        }
        downloads[index].queueJobId = job
        // The daemon gives links without user and password.
        if let url = (snapshot["job"] as? [String: Any])?["url"] as? String { downloads[index].url = url }
        // An event may have come first and made a row of its own.
        downloads.removeAll { $0.queueJobId == job && $0.id != row }
        showJob(snapshot)
        if queueRevisions[job] != nil { refreshJob(job) }
    }

    /// Looks for the downloads without an answer among all the daemon's
    /// jobs; the ones it does not have are sent again.
    func settleUnknown(with jobs: [[String: Any]]) {
        jobs.forEach { confirmUnknown($0) }
        for row in unconfirmed.keys where unconfirmed[row]?.step == .unknown { unconfirmed[row]?.step = .waiting }
        sendWaiting()
    }

    /// Whether `snapshot` is one of the downloads without an answer.
    @discardableResult
    func confirmUnknown(_ snapshot: [String: Any]) -> Bool {
        guard let id = Self.jobId(snapshot), let url = (snapshot["job"] as? [String: Any])?["url"] as? String,
              !downloads.contains(where: { $0.queueJobId == id }),
              let row = downloads.last(where: { row in
                  guard let sent = unconfirmed[row.id], sent.step == .unknown else { return false }
                  return id > sent.after && Self.sameLink(row.url, url)
              }) else { return false }
        confirm(row.id, snapshot)
        return true
    }

    /// The daemon's links have no user or password.
    static func sameLink(_ sent: String, _ job: String) -> Bool {
        func bare(_ link: String) -> String {
            guard var parts = URLComponents(string: link), parts.user != nil || parts.password != nil else { return link }
            parts.user = nil
            parts.password = nil
            return parts.string ?? link
        }
        return bare(sent) == bare(job)
    }

    // MARK: Without the queue

    private func runHere(_ row: UUID, because reason: String? = nil) {
        unconfirmed[row] = nil
        guard let download = downloads.first(where: { $0.id == row }), download.status == .pending else { return }
        if let reason { queueError = reason }
        executeDownload(download, advanced: download.isAdvanced)
    }
}
