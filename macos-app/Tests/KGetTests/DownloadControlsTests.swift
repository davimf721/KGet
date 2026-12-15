import XCTest
@testable import KGet

/// The menu bar panel and the main window both read these rules, so a
/// download shows the same pause, resume and cancel controls in each.
final class DownloadControlsTests: XCTestCase {
    private func download(_ status: DownloadStatus, torrent: Bool = false) -> Download {
        Download(id: UUID(), url: "https://example.com/file.iso", outputPath: "/tmp",
                 fullFilePath: "/tmp/file.iso", status: status, progress: 0,
                 speed: "", eta: "", isTorrent: torrent)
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
