import XCTest
@testable import KGet

/// The menu bar panel and the main window both read these rules, so a
/// download shows the same pause, resume and cancel controls in each.
final class DownloadControlsTests: KGetTestCase {
    private func download(_ status: DownloadStatus, torrent: Bool = false) -> Download {
        Download(id: UUID(), url: "https://example.com/file.iso", outputPath: "/tmp",
                 fullFilePath: "/tmp/file.iso", status: status, progress: 0,
                 speed: "", eta: "", isTorrent: torrent)
    }

    func testNamesOfStartingAgain() {
        XCTAssertEqual(download(.failed).restartTitle, "Retry")
        XCTAssertEqual(download(.cancelled).restartTitle, "Retry")
        XCTAssertEqual(download(.completed).restartTitle, "Download Again")
    }

    /// The words of `TorrentStall::text` in src/events.rs.
    func testATorrentThatStandsStillSaysWhy() {
        var dl = download(.downloading, torrent: true)
        func stats(_ stall: String?, _ secs: Int?) {
            DownloadManager.apply(KEvent(event: "torrent_stats", raw: [
                "peers": 0, "stall": stall ?? NSNull(), "stalled_secs": secs ?? NSNull(),
            ]), to: &dl)
        }
        dl.speed = "2 MB/s"
        dl.eta = "9s"
        stats("metadata", 14)
        XCTAssertNil(dl.stallNotice, "a normal wait")
        XCTAssertTrue(dl.waitsForFiles, "but there is no percent to show")
        XCTAssertEqual(dl.speed, "2 MB/s")
        for (stall, text) in [
            ("metadata", "Looking for peers that have this torrent"),
            ("no_peers", "No peers found yet"),
            ("unreachable", "No peer can be reached; this network may block BitTorrent, or the peers are offline"),
            ("waiting", "Connected, waiting for a peer to send data"),
            ("a newer reason", "Waiting for data"),
        ] {
            stats(stall, 75)
            XCTAssertEqual(dl.stallNotice, "\(text) (1m 15s). KGet keeps trying.")
            XCTAssertEqual(dl.waitsForFiles, stall == "metadata")
        }
        XCTAssertEqual(dl.speed + dl.eta, "", "those of the last data are gone")
        for stopped in [DownloadStatus.paused, .failed, .cancelled, .pending] {
            stats("no_peers", 3725)
            XCTAssertNotNil(dl.stallNotice)
            dl.status = stopped
            XCTAssertNil(dl.stallNotice)
            DownloadManager.apply(KEvent(event: "progress", raw: ["percent": 12]), to: &dl)
            dl.status = .downloading
            XCTAssertNil(dl.stallNotice, "an old reason after \(stopped)")
            XCTAssertFalse(dl.waitsForFiles)
        }
        stats("no_peers", 20)
        stats(nil, nil)
        XCTAssertNil(dl.stallNotice, "data came")
    }

    func testVerifyingShowsItsOwnProgress() {
        var dl = download(.verifying)
        dl.progress = 100
        dl.verificationProgress = 40
        XCTAssertEqual(dl.shownProgress, 40)
        dl.status = .downloading
        XCTAssertEqual(dl.shownProgress, 100)
    }

    func testSizesAndSpeedsHaveTheSameBase() {
        let digits = { (text: String) in text.filter(\.isNumber).prefix(1) }
        XCTAssertEqual(digits(Formatters.formatBytes(3 * 1024 * 1024)), "3")
        XCTAssertEqual(digits(Formatters.formatSpeed(3 * 1024 * 1024)), "3")
        XCTAssertTrue(Formatters.formatBytes(1_000_000).contains("KB"))
        XCTAssertTrue(Formatters.formatSpeed(1_000_000).contains("KB"))
    }

    func testHistoryHasNoSizeForAFailureWithoutOne() throws {
        let size = { (status: String, bytes: String) throws -> String? in
            let json = """
                {"id":"1","url":"https://example.com/a","filename":"a","output_dir":"/tmp",
                 "status":"\(status)","bytes_total":\(bytes),"created_at":1}
                """
            return try JSONDecoder().decode(HistoryEntry.self, from: Data(json.utf8)).bytesFormatted
        }
        XCTAssertNil(try size("failed", "0"))
        XCTAssertNil(try size("failed", "null"))
        XCTAssertNotNil(try size("completed", "0"))
        XCTAssertNotNil(try size("failed", "2048"))
    }

    func testDownloadingCanPauseAndCancelButNotResume() {
        let dl = download(.downloading)
        XCTAssertTrue(dl.canPause)
        XCTAssertFalse(dl.canResume)
        XCTAssertTrue(dl.canCancel)
    }

    func testPausedCanResumeAndCancelButNotPause() {
        let dl = download(.paused)
        XCTAssertFalse(dl.canPause)
        XCTAssertTrue(dl.canResume)
        XCTAssertTrue(dl.canCancel)
    }

    func testPendingCanBeCancelled() {
        let dl = download(.pending)
        XCTAssertFalse(dl.canPause)
        XCTAssertFalse(dl.canResume)
        XCTAssertTrue(dl.canCancel)
    }

    func testTorrentCannotPause() {
        let dl = download(.downloading, torrent: true)
        XCTAssertFalse(dl.canPause)
        XCTAssertTrue(dl.canCancel)
    }

    func testFinishedAndPostProcessingDownloadsHaveNoControls() {
        for status in [DownloadStatus.completed, .failed, .cancelled, .verifying, .extracting] {
            let dl = download(status)
            XCTAssertFalse(dl.canPause, "\(status)")
            XCTAssertFalse(dl.canResume, "\(status)")
            XCTAssertFalse(dl.canCancel, "\(status)")
            if [.completed, .failed, .cancelled].contains(status) {
                XCTAssertFalse(dl.isInFlight, "\(status)")
            }
        }
    }

    func testPausedStaysInFlightSoThePanelKeepsListingIt() {
        for status in [DownloadStatus.pending, .downloading, .paused, .verifying, .extracting] {
            XCTAssertTrue(download(status).isInFlight, "\(status)")
        }
    }
}
