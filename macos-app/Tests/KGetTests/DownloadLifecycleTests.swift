import XCTest
@testable import KGet

/// Drives DownloadManager against a fake kget that, like the real one, needs
/// time to save its resume state after SIGINT. Regression for KGE-77: a resume
/// issued before the paused process exited used to run two processes on the
/// same file and leave the download Cancelled.
final class DownloadLifecycleTests: XCTestCase {
    private var dir: URL!
    private var log: URL!
    private var manager: DownloadManager!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("kget-lifecycle-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        log = dir.appendingPathComponent("log")
        let fake = dir.appendingPathComponent("fake-kget")
        // First run: loop until SIGINT, then take 0.8 s to exit with 130.
        // Run with -c (resume): finish after 0.2 s with 0.
        try """
        #!/bin/sh
        LOG='\(log.path)'
        for a in "$@"; do [ "$a" = "-c" ] && resumed=1; done
        if [ -n "$resumed" ]; then
            echo "start $$ 1" >> "$LOG"; sleep 0.2; echo "exit $$" >> "$LOG"; exit 0
        fi
        trap 'sleep 0.8; echo "exit $$" >> "$LOG"; exit 130' INT
        echo "start $$ 0" >> "$LOG"
        while true; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)

        // Any kget-bin these tests start inherits this, so it can never write
        // to the real history.db or config.json.
        setenv("KGET_CONFIG_DIR", dir.appendingPathComponent("config").path, 1)
        manager = DownloadManager()
        // UNUserNotificationCenter aborts outside an app bundle.
        manager.showNotifications = false
        manager.verifyISOIntegrity = false
        manager.kgetBinaryPath = { fake.path }
    }

    override func tearDownWithError() throws {
        manager.downloads.forEach(manager.cancelDownload)
        spin(0.05)
        try? FileManager.default.removeItem(at: dir)
    }

    // MARK: - Helpers

    private func spin(_ seconds: TimeInterval) {
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
    }

    @discardableResult
    private func waitUntil(_ timeout: TimeInterval = 6, _ condition: () -> Bool) -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if condition() { return true }
            spin(0.01)
        }
        return condition()
    }

    private func firstRunStarts() -> Int {
        logLines().filter { $0.hasPrefix("start") && $0.hasSuffix(" 0") }.count
    }

    private func start(_ name: String) -> UUID {
        let before = firstRunStarts()
        XCTAssertTrue(manager.startDownload(url: "https://example.com/\(name).bin", outputPath: dir.path, advanced: false))
        var id: UUID?
        waitUntil { id = self.manager.downloads.first { $0.url.hasSuffix("\(name).bin") }?.id; return id != nil }
        let found = id!
        XCTAssertTrue(waitUntil { self.status(found) == .downloading }, "never started")
        // The fake has installed its SIGINT trap once it logs its start.
        XCTAssertTrue(waitUntil { self.firstRunStarts() > before }, "fake kget never ran")
        return found
    }

    private func status(_ id: UUID) -> DownloadStatus? {
        manager.downloads.first { $0.id == id }?.status
    }

    private func download(_ id: UUID) -> Download {
        manager.downloads.first { $0.id == id }!
    }

    private func logLines() -> [String] {
        ((try? String(contentsOf: log, encoding: .utf8)) ?? "")
            .split(separator: "\n").map(String.init)
    }

    /// Most fake kget processes alive at once, replayed from the log.
    private func maxConcurrentProcesses() -> Int {
        var running = 0, peak = 0
        for line in logLines() {
            if line.hasPrefix("start") { running += 1 } else if line.hasPrefix("exit") { running -= 1 }
            peak = max(peak, running)
        }
        return peak
    }

    private func resumedStarts() -> Int {
        logLines().filter { $0.hasPrefix("start") && $0.hasSuffix(" 1") }.count
    }

    // MARK: - Tests

    func testResumeRightAfterPauseWaitsForTheOldProcessAndCompletes() {
        let id = start("a")
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .paused })
        spin(0.05)
        manager.resumeDownload(download(id))

        XCTAssertTrue(waitUntil { self.status(id) == .completed }, "ended as \(String(describing: status(id)))")
        XCTAssertEqual(maxConcurrentProcesses(), 1, logLines().joined(separator: "\n"))
        XCTAssertEqual(resumedStarts(), 1)
    }

    func testPauseAllThenResumeAllCompletesEveryDownload() {
        let a = start("a"), b = start("b")
        manager.pauseAll()
        XCTAssertTrue(waitUntil { self.status(a) == .paused && self.status(b) == .paused })
        spin(0.1)
        manager.resumeAll()

        XCTAssertTrue(waitUntil { self.status(a) == .completed && self.status(b) == .completed },
                      "ended as \(String(describing: status(a))), \(String(describing: status(b)))")
        XCTAssertEqual(maxConcurrentProcesses(), 2, logLines().joined(separator: "\n"))
        XCTAssertEqual(resumedStarts(), 2)
    }

    func testDoubleResumeStartsOneProcess() {
        let id = start("a")
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .paused })
        let paused = download(id)
        manager.resumeDownload(paused)
        manager.resumeDownload(paused)

        XCTAssertTrue(waitUntil { self.status(id) == .completed })
        spin(0.3)
        XCTAssertEqual(resumedStarts(), 1, logLines().joined(separator: "\n"))
        XCTAssertEqual(status(id), .completed)
    }

    func testCancelWhileResumeIsWaitingStaysCancelled() {
        let id = start("a")
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .paused })
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .pending })
        manager.cancelDownload(download(id))

        spin(1.2)
        XCTAssertEqual(status(id), .cancelled)
        XCTAssertEqual(resumedStarts(), 0, logLines().joined(separator: "\n"))
    }

    func testRestartOfACompletedDownloadRunsItAgain() {
        let id = start("a")
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .paused })
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .completed })
        XCTAssertEqual(resumedStarts(), 1)

        manager.retryDownload(download(id))
        XCTAssertTrue(waitUntil { self.resumedStarts() == 2 }, logLines().joined(separator: "\n"))
        XCTAssertTrue(waitUntil { self.status(id) == .completed })
    }

    func testCancelBeforeAResumeLaunchesKeepsItCancelled() {
        let id = start("a")
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .paused })
        spin(1.0) // the old process has exited: the resume launches at once
        // Main-queue order: resume block (status .pending, queues the launch),
        // then this cancel, then the launch, which must see .cancelled.
        manager.resumeDownload(download(id))
        manager.cancelDownload(download(id))

        spin(0.5)
        XCTAssertEqual(status(id), .cancelled)
        XCTAssertEqual(resumedStarts(), 0, logLines().joined(separator: "\n"))
    }

    func testPauseAllSkipsDownloadsThatCannotPause() {
        let a = start("a")
        manager.pauseDownload(download(a))
        XCTAssertTrue(waitUntil { self.status(a) == .paused })
        spin(1.0) // old process gone
        manager.pauseAll()
        spin(0.1)
        XCTAssertEqual(status(a), .paused)
    }
}
