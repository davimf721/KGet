import XCTest
@testable import KGet

/// Drives DownloadManager against a fake kget that, like the real one, needs
/// time to save its resume state after SIGINT. Regression for KGE-77: a resume
/// issued before the paused process exited used to run two processes on the
/// same file and leave the download Cancelled.
final class DownloadLifecycleTests: KGetTestCase {
    private var dir: URL!
    private var log: URL!
    private var manager: DownloadManager!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("kget-lifecycle-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        log = dir.appendingPathComponent("log")
        let fake = dir.appendingPathComponent("fake-kget")
        // First run: loop until SIGINT, then take 0.8 s to exit with 130. The
        // loop also ends without the test runner: an interrupted run sends none.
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
        while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)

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

    /// The old process ended, and the app did not hear of it yet: its exit code
    /// (130) is not the end of the new run.
    func testResumeBetweenTheExitAndItsHandlerGoesOn() {
        let a = start("a")
        manager.pauseDownload(download(a))
        XCTAssertTrue(waitUntil { self.status(a) == .paused })
        manager.resumeDownload(download(a))
        // The main queue is held until the old process is gone (0.8 s).
        let end = Date().addingTimeInterval(6)
        while Date() < end, !logLines().contains(where: { $0.hasPrefix("exit") }) { usleep(20_000) }
        usleep(400_000)
        XCTAssertTrue(waitUntil { self.status(a) == .completed }, "\(String(describing: status(a)))")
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

    /// The last event comes right before the exit: many short runs at once.
    func testEveryLineOfAProcessArrivesOnceAndInOrder() throws {
        let fake = dir.appendingPathComponent("fake-short")
        try """
        #!/bin/sh
        echo '{"v":1,"event":"started","url":"x","protocol":"http"}'
        n=1; while [ $n -le 25 ]; do echo '{"v":1,"event":"progress","bytes":1,"speed_bps":'$n'}'; n=$((n+1)); done
        echo 'Error: the last of stderr' >&2
        echo '{"v":1,"event":"saved","path":"/x/saved.bin","bytes":2048,"kept_existing":false}'
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
        let rounds = 8, each = 25
        for round in 0..<rounds {
            for n in 0..<each {
                XCTAssertTrue(manager.startDownload(url: "https://example.com/\(round)-\(n).bin", outputPath: dir.path, advanced: false))
            }
            XCTAssertTrue(waitUntil(20) {
                self.manager.downloads.count == (round + 1) * each
                    && self.manager.downloads.allSatisfy { $0.status == .completed }
            })
        }
        let lost = manager.downloads.filter { $0.savedFile == nil }.count
        XCTAssertEqual(lost, 0, "`saved` lost, of \(rounds * each)")
        let numbers = (1...25).map(Double.init)
        XCTAssertEqual(manager.downloads.map(\.speedHistory).filter { $0 != numbers }, [])
    }

    /// The error a failed run prints last.
    func testTheLastErrorLineIsNotLost() throws {
        let fake = dir.appendingPathComponent("fake-error")
        try "#!/bin/sh\necho 'Error: disk is full' >&2\nexit 1\n".write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
        for n in 0..<50 {
            XCTAssertTrue(manager.startDownload(url: "https://example.com/\(n).bin", outputPath: dir.path, advanced: false))
        }
        XCTAssertTrue(waitUntil(20) {
            self.manager.downloads.count == 50 && self.manager.downloads.allSatisfy { $0.status == .failed }
        })
        XCTAssertEqual(manager.downloads.filter { $0.error != "disk is full" }.count, 0, "of 50")
    }

    /// As yt-dlp or ffmpeg could: a program kget started keeps the pipes open.
    func testAProgramLeftRunningDoesNotHoldTheApp() throws {
        // One only holds them, the other writes until nobody reads.
        for (n, child) in ["sleep 5", "/usr/bin/perl -e 'alarm 5; 1 while print \"x\" x 4000, \"\\n\"'"].enumerated() {
            let fake = dir.appendingPathComponent("fake-child\(n)")
            try """
            #!/bin/sh
            echo '{"v":1,"event":"saved","path":"/x/saved.bin","bytes":2048,"kept_existing":false}'
            \(child) &
            sleep 0.05
            """.write(to: fake, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
            manager.kgetBinaryPath = { fake.path }
            XCTAssertTrue(manager.startDownload(url: "https://example.com/\(n).bin", outputPath: dir.path, advanced: false))
            XCTAssertTrue(waitUntil(3) { self.manager.downloads.first?.url.hasSuffix("\(n).bin") == true
                && self.manager.downloads[0].status == .completed }, child)
            XCTAssertNotNil(manager.downloads[0].savedFile, child)
        }
    }

    /// A program that writes faster than the app shows waits for the app.
    /// Counted in bytes, which do not depend on how fast the computer is.
    func testAFloodOfEventsWaitsForTheMainQueue() throws {
        let fake = dir.appendingPathComponent("fake-flood"), count = dir.appendingPathComponent("count")
        // 20,000 events, 2 MB; `count` has how many bytes went into the pipe.
        try """
        #!/bin/sh
        exec /usr/bin/perl -e '
            open(C, ">", "\(count.path)"); $line = "{\\"v\\":1,\\"event\\":\\"progress\\",\\"bytes\\":1,\\"percent\\":";
            for $n (1..20000) {
                $_ = $line . $n / 200 . "}"; $_ .= " " x (99 - length) . "\\n";
                syswrite(STDOUT, $_); $sent += length; sysseek(C, 0, 0); syswrite(C, $sent);
            }
            print "{\\"v\\":1,\\"event\\":\\"saved\\",\\"path\\":\\"/x/a.bin\\",\\"bytes\\":2,\\"kept_existing\\":false}"'
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        func sent() -> Int { (try? String(contentsOf: count, encoding: .utf8)).flatMap { Int($0) } ?? 0 }
        manager.kgetBinaryPath = { fake.path }
        XCTAssertTrue(manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.progress ?? 0 > 0 })

        let before = sent()
        usleep(1_000_000) // the main queue is busy
        // At most a full pipe (64 KB), the batch on its way and the start of another.
        XCTAssertLessThan(sent() - before, 4 * 65_536)

        XCTAssertTrue(waitUntil(30) { self.manager.downloads[0].status == .completed })
        XCTAssertEqual(sent(), 2_000_000)
        XCTAssertEqual(manager.downloads[0].progress, 100)
        XCTAssertNotNil(manager.downloads[0].savedFile, "the last line has no end")
    }

    /// A program kget left running may write for ever.
    func testAReadTakesOnlyWhatIsInThePipe() throws {
        let pipe = Pipe(), written = expectation(description: "written")
        let fd = pipe.fileHandleForReading.fileDescriptor
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        DispatchQueue.global().async {
            pipe.fileHandleForWriting.write(Data(repeating: 0x78, count: 4_000_000))
            try? pipe.fileHandleForWriting.close()
            written.fulfill()
        }
        var total = 0, most = 0, isClosed = false
        while !isClosed {
            let read = OutputReader.waiting(in: fd)
            total += read.data.count
            most = max(most, read.data.count)
            isClosed = read.isClosed
        }
        wait(for: [written], timeout: 10)
        XCTAssertEqual(total, 4_000_000)
        XCTAssertLessThanOrEqual(most, 65_536)
    }

    // MARK: - Live streams: each run records a file of its own

    /// A kget that records a live stream until SIGINT, as the real one does:
    /// `rec1.mp4` in the first run, `rec2.mp4` in the next. `kept` is the
    /// end of its `saved` event; `exit` is how it ends after that.
    private func useLiveStream(kept: String, exit: String = "exit 130") throws {
        let fake = dir.appendingPathComponent("fake-live")
        try """
        #!/bin/sh
        cd '\(dir.path)' || exit 1
        n=1; while [ -e rec$n.part ] || [ -e rec$n.mp4 ]; do n=$((n+1)); done
        trap 'mv rec$n.part rec$n.mp4
        echo "{\\"v\\":1,\\"event\\":\\"saved\\",\\"path\\":\\"$PWD/rec$n.mp4\\",\\"bytes\\":2048\(kept.replacingOccurrences(of: "\"", with: "\\\""))}"
        echo "{\\"v\\":1,\\"event\\":\\"error\\",\\"message\\":\\"Download cancelled\\"}"
        \(exit)' INT
        echo video > rec$n.part
        echo '{"v":1,"event":"started","url":"https://www.youtube.com/watch?v=live","protocol":"video"}'
        while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
    }

    private func has(_ name: String) -> Bool {
        FileManager.default.fileExists(atPath: dir.appendingPathComponent(name).path)
    }

    /// Records, pauses, and waits for the row to show the recording.
    private func pausedRecording(kept: String = #","kept_existing":false"#) throws -> UUID {
        try useLiveStream(kept: kept)
        XCTAssertTrue(manager.startDownload(url: "https://www.youtube.com/watch?v=live", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.has("rec1.part") && self.manager.downloads.first?.engineURL != nil })
        let id = manager.downloads[0].id
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.download(id).filename == "rec1.mp4" }, download(id).filename)
        XCTAssertEqual(status(id), .paused)
        XCTAssertEqual(download(id).downloadedSize, Formatters.formatBytes(2048))
        return id
    }

    /// The row records another file by then: the first one is not its own.
    func testDeletingWhileALiveStreamRecordsAgainKeepsTheFirstRecording() throws {
        let id = try pausedRecording()
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })

        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertTrue(waitUntil { self.has("rec2.mp4") }, "the recording was not stopped")
        XCTAssertTrue(has("rec1.mp4"), "the first recording was deleted")
        XCTAssertNil(manager.fileNotice)
    }

    /// The engine reports the stop itself as an error; a failure is another thing.
    func testAPauseIsNotAnError() throws {
        for (exit, error) in [("exit 130", nil), ("exit 1", "Download cancelled")] as [(String, String?)] {
            let n = error == nil ? 1 : 2
            try useLiveStream(kept: "", exit: exit)
            XCTAssertTrue(manager.startDownload(url: "https://www.youtube.com/watch?v=live", outputPath: dir.path, advanced: false))
            XCTAssertTrue(waitUntil { self.has("rec\(n).part") && self.manager.downloads.first?.engineURL != nil })
            let id = manager.downloads[0].id
            manager.pauseDownload(download(id))
            XCTAssertTrue(waitUntil { self.download(id).canOpenFile })
            spin(0.5) // it exits
            XCTAssertEqual(status(id), .paused)
            XCTAssertEqual(download(id).error, error, exit)
            manager.downloads = [] // the same link again
        }
    }

    /// Resumed while the paused process still exits, and then removed.
    func testRemovingRightAfterAResumeSaysThatTheRecordingStayed() throws {
        try useLiveStream(kept: "", exit: "sleep 1; exit 130")
        let cases: [(name: String, savedBefore: Bool, savedAfter: Bool, deletes: Bool)] = [
            ("saved before the resume", true, false, true), ("saved after the resume", false, true, true),
            ("saved after the removal", false, false, true), ("only removed", true, false, false),
        ]
        for (index, test) in cases.enumerated() {
            let n = index + 1
            manager.fileNotice = nil
            XCTAssertTrue(manager.startDownload(url: "https://www.youtube.com/watch?v=live", outputPath: dir.path, advanced: false))
            XCTAssertTrue(waitUntil { self.has("rec\(n).part") && self.manager.downloads.first?.engineURL != nil })
            let id = manager.downloads[0].id
            manager.pauseDownload(download(id))
            XCTAssertTrue(waitUntil { self.status(id) == .paused && (!test.savedBefore || self.download(id).canOpenFile) })
            manager.resumeDownload(download(id))
            XCTAssertTrue(waitUntil { self.status(id) == .pending })
            if test.savedAfter {
                XCTAssertTrue(waitUntil { self.has("rec\(n).mp4") })
                spin(0.3)
            }
            XCTAssertEqual(status(id), .pending, "the next run started too soon to test this")
            manager.deleteDownload(download(id), deleteFile: test.deletes)
            waitUntil(test.deletes ? 6 : 1.5) { self.manager.fileNotice != nil }
            XCTAssertEqual(manager.fileNotice, test.deletes ? "“rec\(n).mp4” was not deleted, because it is the recording "
                + "of a live stream that was stopped. You can delete it in Finder." : nil, test.name)
            XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty && self.has("rec\(n).mp4") })
            spin(1.2) // the paused run ends
            XCTAssertFalse(has("rec\(n + 1).part"), "recorded again")
        }
    }

    /// A torrent or a file, not a recording: nothing to say about it.
    func testRemovingAnotherDownloadRightAfterAResumeSaysNothing() throws {
        let fake = dir.appendingPathComponent("fake-other"), file = dir.appendingPathComponent("a.bin")
        try """
        #!/bin/sh
        trap 'echo data > "\(file.path)"
        echo "{\\"v\\":1,\\"event\\":\\"saved\\",\\"path\\":\\"\(file.path)\\",\\"bytes\\":5}"
        sleep 1; exit 130' INT
        echo '{"v":1,"event":"started","url":"https://example.com/a.bin","protocol":"http"}'
        while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
        XCTAssertTrue(manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.engineURL != nil })
        let id = manager.downloads[0].id
        manager.pauseDownload(download(id))
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("a.bin") })
        spin(0.3)
        XCTAssertEqual(status(id), .pending, "the next run started too soon to test this")
        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        spin(1.2)
        XCTAssertNil(manager.fileNotice)
        XCTAssertTrue(has("a.bin"))
    }

    func testTheNoticeOfAFileDoesNotHideAnError() throws {
        manager.fileNotice = "It stayed."
        manager.queueAction("pause", 1)
        XCTAssertTrue(waitUntil { self.manager.queueError != nil })
        let error = try XCTUnwrap(manager.queueError)
        XCTAssertEqual(manager.queueProblem, .error(error))
        manager.dismissNotice()
        XCTAssertEqual(manager.queueProblem, .error("It stayed."))
        manager.dismissNotice()
        XCTAssertNil(manager.fileNotice)
    }

    /// Only Dismiss takes it away, or the next one.
    func testOtherActionsKeepTheNoticeOfAFileThatStayed() throws {
        manager.fileNotice = "It stayed."
        manager.queueError = "An older error."
        manager.queueAction("pause", 1)
        XCTAssertNotEqual(manager.queueError, "An older error.")
        XCTAssertEqual(manager.fileNotice, "It stayed.")

        let id = try pausedRecording()
        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertFalse(has("rec1.mp4"))
        XCTAssertEqual(manager.fileNotice, "It stayed.")
    }

    /// The engine closes the recording after the row left the list.
    func testRemovingWhileItRecordsSaysThatTheRecordingStayed() throws {
        func told(_ name: String) -> String {
            "“\(name)” was not deleted, because it is the recording of a live stream that was stopped. "
                + "You can delete it in Finder."
        }
        let id = try pausedRecording(kept: "")
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })
        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty && self.manager.fileNotice != nil })
        XCTAssertEqual(manager.fileNotice, told("rec2.mp4"))

        // Paused, and removed before the file was closed; then only "Remove".
        for deletes in [true, false] {
            manager.fileNotice = nil
            let n = deletes ? 3 : 4
            XCTAssertTrue(manager.startDownload(url: "https://www.youtube.com/watch?v=live", outputPath: dir.path, advanced: false))
            XCTAssertTrue(waitUntil { self.has("rec\(n).part") && self.manager.downloads.first?.engineURL != nil })
            manager.pauseDownload(manager.downloads[0])
            manager.deleteDownload(manager.downloads[0], deleteFile: deletes)
            XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty && self.has("rec\(n).mp4") })
            waitUntil(deletes ? 6 : 0.5) { self.manager.fileNotice != nil }
            XCTAssertEqual(manager.fileNotice, deletes ? told("rec3.mp4") : nil)
        }
        XCTAssertTrue(has("rec1.mp4") && has("rec2.mp4") && has("rec3.mp4"))
    }

    func testAStoppedRecordingCanBeOpenedWhileItsFileIsThere() throws {
        let id = try pausedRecording(kept: "")
        XCTAssertTrue(download(id).canOpenFile)
        let file = dir.appendingPathComponent("rec1.mp4"), away = dir.appendingPathComponent("away.mp4")
        try FileManager.default.moveItem(at: file, to: away)
        manager.checkRecordings()
        XCTAssertFalse(download(id).canOpenFile)
        try FileManager.default.moveItem(at: away, to: file)
        manager.checkRecordings()
        XCTAssertTrue(download(id).canOpenFile)

        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })
        // Stopped, and the second file not closed yet.
        var stopped = download(id)
        stopped.status = .cancelled
        XCTAssertFalse(stopped.canOpenFile)
        manager.cancelDownload(download(id))
        XCTAssertTrue(waitUntil { self.status(id) == .cancelled && self.download(id).canOpenFile })
        XCTAssertEqual(download(id).filename, "rec2.mp4")
    }

    /// Cancelled while the command of a rule ran, a download has said what it
    /// saved, like a stopped recording.
    func testOtherStoppedDownloadsCannotBeOpened() throws {
        let file = dir.appendingPathComponent("a.mp4")
        try Data("data".utf8).write(to: file)
        let cases: [(kind: String, kept: Bool?, opens: Bool)] = [
            ("http", false, false), ("http", nil, false), ("video", false, false), ("video", true, false), ("video", nil, true),
        ]
        for (kind, kept, opens) in cases {
            var row = manager.createDownload(url: "https://example.com/a.mp4", outputPath: dir.path, advanced: false)
            let end = kept.map { #","kept_existing":\#($0)"# } ?? ""
            for line in [#"{"v":1,"event":"started","url":"x","protocol":"\#(kind)"}"#,
                         #"{"v":1,"event":"saved","path":"\#(file.path)","bytes":4\#(end)}"#] {
                DownloadManager.apply(try XCTUnwrap(KEvent(line: line)), to: &row)
            }
            XCTAssertFalse(row.canOpenFile, "still running")
            manager.downloads = []
            for status in [DownloadStatus.paused, .cancelled] {
                row.status = status
                XCTAssertEqual(row.canOpenFile, opens, "\(kind) \(String(describing: kept))")
                // The same from the daemon.
                manager.showJob(["id": 7, "state": "\(status)", "protocol": kind, "path": file.path,
                                 "kept_existing": kept as Any? ?? NSNull(),
                                 "job": ["url": "https://example.com/a.mp4", "output": dir.path + "/"]])
                XCTAssertEqual(manager.downloads[0].status, status)
                XCTAssertEqual(manager.downloads[0].canOpenFile, opens, "\(kind) \(String(describing: kept)) in the queue")
            }
            row.status = .failed
            XCTAssertFalse(row.canOpenFile)
            row.status = .completed
            XCTAssertTrue(row.canOpenFile)
        }
    }

    func testAResumedLiveStreamNoLongerShowsTheEarlierRecording() throws {
        let id = try pausedRecording()
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })
        XCTAssertEqual(download(id).filename, "watch")
        XCTAssertEqual(download(id).downloadedSize, "")
        XCTAssertEqual(download(id).progress, 0)
        XCTAssertNil(download(id).savedFile)

        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.download(id).filename == "rec2.mp4" }, download(id).filename)
        // What the row shows is what this deletes.
        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { !self.has("rec2.mp4") })
        XCTAssertTrue(has("rec1.mp4"))
    }

    func testAPausedLiveStreamComesBackWithoutTheEarlierRecording() throws {
        _ = try pausedRecording()
        let name = dir.appendingPathComponent("preferences").path, defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        var stopped = false
        manager.stopOwn(goOnLater: false, defaults: defaults) { stopped = true }
        XCTAssertTrue(waitUntil { stopped })
        XCTAssertEqual(manager.downloads[0].filename, "rec1.mp4", "still on the screen")

        manager.downloads = []
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(manager.downloads.map(\.filename), ["watch"])
        XCTAssertEqual(manager.downloads.map(\.status), [.paused])
        XCTAssertEqual(manager.downloads[0].progress, 0)
        XCTAssertTrue(has("rec1.mp4"))
    }

    func testAPausedRecordingCanBeOpenedAfterTheAppOpensAgain() throws {
        let id = try pausedRecording(kept: "")
        let name = dir.appendingPathComponent("preferences").path, defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        func reopen() {
            var stopped = false
            manager.stopOwn(goOnLater: true, defaults: defaults) { stopped = true }
            XCTAssertTrue(waitUntil { stopped })
            manager.downloads = []
            manager.resumeAfterUpdate(defaults: defaults)
            XCTAssertEqual(manager.downloads.map(\.status), [.paused])
        }
        // Twice: what comes back is saved again.
        for _ in 0..<2 {
            reopen()
            XCTAssertEqual(download(id).filename, "rec1.mp4")
            XCTAssertEqual(download(id).downloadedSize, Formatters.formatBytes(2048))
            XCTAssertTrue(download(id).canOpenFile)
        }

        // Gone while the app was closed.
        let file = dir.appendingPathComponent("rec1.mp4"), away = dir.appendingPathComponent("away.mp4")
        try FileManager.default.moveItem(at: file, to: away)
        reopen()
        XCTAssertFalse(download(id).canOpenFile)
        try FileManager.default.moveItem(at: away, to: file)
        reopen()

        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })
        XCTAssertEqual(download(id).filename, "watch")
        XCTAssertFalse(download(id).canOpenFile)
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { self.download(id).filename == "rec2.mp4" }, download(id).filename)

        // "Delete File" keeps it, and says so.
        reopen()
        manager.deleteDownload(download(id), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertTrue(has("rec1.mp4") && has("rec2.mp4"))
        XCTAssertEqual(manager.fileNotice, "“rec2.mp4” was not deleted, because it is the recording of a live stream "
            + "that was stopped. You can delete it in Finder.")
    }

    /// The app ended without quitting: nothing ran but what runs all the time.
    func testPausedDownloadsComeBackAfterACrash() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate"
        func afterACrash() -> [Download] {
            let next = DownloadManager()
            next.showNotifications = false
            next.kgetBinaryPath = { nil }
            let copy = "\(name)-copy", kept = UserDefaults(suiteName: copy)!
            defer { kept.removePersistentDomain(forName: copy) }
            kept.set(defaults.data(forKey: key), forKey: key)
            next.resumeAfterUpdate(defaults: kept)
            return next.downloads
        }
        manager.resumeAfterUpdate(defaults: defaults)
        try useLiveStream(kept: "")
        XCTAssertTrue(manager.startDownload(url: "https://www.youtube.com/watch?v=live", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.has("rec1.part") && self.manager.downloads.first?.engineURL != nil })
        let id = manager.downloads[0].id
        XCTAssertTrue(afterACrash().isEmpty, "its kget still runs")

        manager.pauseDownload(download(id))
        XCTAssertNil(defaults.data(forKey: key), "its kget did not end yet")
        XCTAssertTrue(waitUntil { defaults.data(forKey: key) != nil })
        let back = afterACrash()
        XCTAssertEqual(back.map(\.filename), ["rec1.mp4"])
        XCTAssertEqual(back.map(\.status), [.paused])
        XCTAssertEqual(back.map(\.canOpenFile), [true])

        // Written only when something about a paused one changes.
        defaults.removeObject(forKey: key)
        manager.downloads.append(Download(id: UUID(), url: "https://me:s3cret@example.com/a.bin", outputPath: dir.path,
                                          fullFilePath: dir.path + "/a.bin", status: .downloading, progress: 1, speed: "", eta: ""))
        for progress in 2...5 { manager.downloads[1].progress = Double(progress) }
        XCTAssertNil(defaults.data(forKey: key))
        manager.downloads[1].status = .paused
        let data = try XCTUnwrap(defaults.data(forKey: key))
        XCTAssertFalse(String(decoding: data, as: UTF8.self).contains("s3cret"))
        XCTAssertEqual(afterACrash().map(\.status), [.paused, .failed])

        // Goes on: its kget runs again, so it does not come back.
        manager.downloads.remove(at: 1)
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.has("rec2.part") && self.status(id) == .downloading })
        XCTAssertNil(defaults.data(forKey: key))
    }

    /// Counts what is written of the list.
    private final class CountingDefaults: UserDefaults {
        var writes = 0
        override func set(_ value: Any?, forKey name: String) { writes += 1; super.set(value, forKey: name) }
        /// It may call `set` with nil: one write all the same.
        override func removeObject(forKey name: String) {
            let before = writes
            super.removeObject(forKey: name)
            writes = before + 1
        }
    }

    /// What the app shows when it opens with the list as it is in `defaults`.
    private func afterACrash(_ defaults: UserDefaults) -> [Download] {
        let next = DownloadManager(), copy = dir.path + "/prefs-copy", kept = UserDefaults(suiteName: copy)!
        next.showNotifications = false
        next.kgetBinaryPath = { nil }
        defer { kept.removePersistentDomain(forName: copy) }
        kept.set(defaults.data(forKey: "downloadsToResumeAfterUpdate"), forKey: "downloadsToResumeAfterUpdate")
        next.resumeAfterUpdate(defaults: kept)
        return next.downloads
    }

    /// A kget that says it started, sends 300 progress events and waits.
    private func useProgress(protocol kind: String = "http", url: String) throws {
        let fake = dir.appendingPathComponent("progress-kget")
        try """
        #!/bin/sh
        trap 'exit 130' INT
        echo '{"v":1,"event":"started","url":"\(url)","protocol":"\(kind)","output":""}'
        i=0; while [ $i -lt 300 ]; do i=$((i+1)); echo '{"v":1,"event":"progress","bytes":'$i',"total":1000,"percent":'$((i/10))'}'; done
        while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
    }

    func testADownloadThatRanAtACrashComesBackPausedAndIsNotSavedAtEveryEvent() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(CountingDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        manager.resumeAfterUpdate(defaults: defaults)
        defaults.writes = 0
        try useProgress(url: "https://example.com/a.bin")
        XCTAssertTrue(manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.progress == 30 })
        XCTAssertEqual(defaults.writes, 1, "when it started, and not for its 300 events")
        let back = afterACrash(defaults)
        XCTAssertEqual(back.map(\.filename), ["a.bin"])
        XCTAssertEqual(back.map(\.status), [.paused], "nothing starts by itself")

        let id = manager.downloads[0].id
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { !self.manager.hasProcess(id) })
        XCTAssertEqual(defaults.writes, 2)
        XCTAssertEqual(afterACrash(defaults).map(\.progress), [30])
        manager.deleteDownload(download(id))
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertEqual(defaults.writes, 3)
        XCTAssertTrue(afterACrash(defaults).isEmpty)
        print("WRITES: \(defaults.writes) for start, 300 progress events, pause and remove")
    }

    func testARunningDownloadIsSavedWithoutSecretsAndVideosAreNot() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        manager.resumeAfterUpdate(defaults: defaults)
        for (link, shown, asks) in [("https://example.com/a.bin?token=s3cret", "https://example.com/a.bin?token=***", true),
                                    ("https://me:s3cret@example.com/a.bin", "https://example.com/a.bin", true),
                                    ("https://example.com/a.bin?page=2", "https://example.com/a.bin?page=2", false)] {
            try useProgress(url: shown)
            XCTAssertTrue(manager.startDownload(url: link, outputPath: dir.path, advanced: false))
            XCTAssertTrue(waitUntil { self.manager.downloads.first?.progress == 30 })
            let list = String(decoding: try XCTUnwrap(defaults.data(forKey: "downloadsToResumeAfterUpdate")), as: UTF8.self)
            XCTAssertFalse(list.contains("s3cret"), link)
            XCTAssertEqual(afterACrash(defaults).map(\.status), [asks ? .failed : .paused], link)
            XCTAssertEqual(afterACrash(defaults).map(\.asksForLink), [asks], link)
            manager.deleteDownload(manager.downloads[0])
            XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        }
        try useProgress(protocol: "video", url: "https://example.com/page")
        XCTAssertTrue(manager.startDownload(url: "https://example.com/page", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.progress == 30 })
        XCTAssertTrue(afterACrash(defaults).isEmpty)
    }

    /// Resumed before the engine said that the older list may be cleaned.
    func testARunningDownloadOfAnOlderListIsCleanedToo() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate", go = dir.appendingPathComponent("go")
        func saved() -> String { String(decoding: defaults.data(forKey: key) ?? Data(), as: UTF8.self) }
        let fake = dir.appendingPathComponent("two-kget")
        try """
        #!/bin/sh
        if [ "$1" = config ]; then
            until [ -e '\(go.path)' ] || ! kill -0 $PPID; do sleep 0.02; done
            echo '\(Self.sure)'; exit
        fi
        trap 'exit 130' INT
        echo '{"v":1,"event":"started","url":"https://example.com/a.bin?token=***","protocol":"http","output":""}'
        echo '{"v":1,"event":"progress","bytes":300,"total":1000,"percent":30}'
        while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
        """.write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
        defaults.set(oldList("https://example.com/a.bin?token=s3cret"), forKey: key)
        manager.resumeAfterUpdate(defaults: defaults)
        manager.resumeDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { self.manager.downloads[0].progress == 30 })
        XCTAssertTrue(saved().contains("s3cret"), "no answer yet")
        try Data().write(to: go)
        XCTAssertTrue(waitUntil { !saved().contains("s3cret") }, saved())
        XCTAssertTrue(saved().contains("a.bin"))
        XCTAssertEqual(manager.downloads[0].status, .downloading)
        XCTAssertEqual(afterACrash(defaults).map(\.asksForLink), [true])
    }

    /// Paused before the engine refused it: the other kget may still go on.
    func testAPauseDoesNotForgetTheKgetThatWasLeftRunning() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let file = dir.appendingPathComponent("a.bin"), id = UUID()
        defaults.set(try JSONEncoder().encode([SavedDownload(
            id: id, url: "https://example.com/a.bin", hadAccessData: false, outputPath: dir.path, fullFilePath: file.path,
            progress: 0, isISO: false, isTorrent: false, verifyIntegrity: false, isAdvanced: false, expectedSHA256: nil,
            wasRunning: false, recording: nil, engineURL: "https://example.com/a.bin", secretRemoved: false,
            engineURLIsWhole: nil, runningSince: Date())]), forKey: "downloadsToResumeAfterUpdate")
        try useProgress(url: "https://example.com/a.bin")
        manager.resumeAfterUpdate(defaults: defaults)
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil { self.download(id).progress == 30 })
        manager.pauseDownload(download(id))
        XCTAssertTrue(waitUntil { !self.manager.hasProcess(id) })

        try Data("all".utf8).write(to: file) // the other one ends
        manager.resumeDownload(download(id))
        XCTAssertTrue(waitUntil(1) { self.download(id).status == .failed }, "\(download(id).status)")
        XCTAssertFalse(manager.hasProcess(id))
        XCTAssertEqual(download(id).error?.contains("is already in the folder"), true)
    }

    func testADownloadThatEndedWithTheAppClosedDoesNotComeBack() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        manager.resumeAfterUpdate(defaults: defaults)
        try useProgress(url: "https://example.com/a.bin")
        XCTAssertTrue(manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.progress == 30 })
        let file = dir.appendingPathComponent("a.bin"), part = dir.appendingPathComponent("a.bin.part")
        XCTAssertEqual(afterACrash(defaults).count, 1)
        try Data("part".utf8).write(to: part)
        XCTAssertEqual(afterACrash(defaults).count, 1, "not complete")
        try Data("all".utf8).write(to: file)
        XCTAssertEqual(afterACrash(defaults).count, 1, "complete, but something is half done")
        try FileManager.default.removeItem(at: part)
        XCTAssertTrue(afterACrash(defaults).isEmpty)

        XCTAssertFalse(DownloadManager.wasFinished(file.path, since: Date().addingTimeInterval(60)), "an older file")
        XCTAssertFalse(DownloadManager.wasFinished(dir.path, since: .distantPast), "a folder")
    }

    func testALogoutStopsTheAppsOwnDownloadsAndKeepsThemPaused() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(manager.queueAtQuit(stopsOwn: true, defaults: defaults) {}, .terminateNow)
        XCTAssertTrue(manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first.map { self.manager.hasProcess($0.id) } == true })
        XCTAssertTrue(waitUntil { self.text(self.log).contains("start ") })
        var quit = false
        XCTAssertEqual(manager.queueAtQuit(stopsOwn: true, defaults: defaults) { quit = true }, .terminateLater)
        XCTAssertNotNil(defaults.data(forKey: "downloadsToResumeAfterUpdate"), "saved before the wait")
        XCTAssertFalse(quit)
        XCTAssertTrue(waitUntil { quit })
        XCTAssertTrue(text(log).contains("exit "), "quit before its kget ended")

        manager.downloads = []
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(manager.downloads.map(\.filename), ["a.bin"])
        spin(0.3)
        XCTAssertEqual(manager.downloads.map(\.status), [.paused], "goes on only when asked")
    }

    /// However the app ends, its list has no password and no secret of a link.
    func testNoSecretOfALinkIsSaved() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate"
        // The link, and the engine's form of it, once it said that it started.
        let links: [(String, String?)] = [
            ("https://example.com/a.bin?token=s3cret&v=1", "https://example.com/a.bin?token=***&v=1"),
            ("https://example.com/b.bin?token=s3cret", nil),
            ("https://me:s3cret@example.com/c.bin", "https://example.com/c.bin"),
            ("https://me:s3cret@example.com/d.bin?token=s3cret", "https://example.com/d.bin?token=***"),
            ("https://www.youtube.com/watch?v=live", "https://www.youtube.com/watch?v=live"),
        ]
        let rows = links.map { link, engine in
            var row = Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/a.bin",
                               status: .paused, progress: 1, speed: "", eta: "")
            row.engineURL = engine
            return row
        }
        for end in ["crash", "logout", "quit", "update"] {
            manager.downloads = []
            manager.resumeAfterUpdate(defaults: defaults)
            manager.downloads = rows
            if end != "crash" { defaults.removeObject(forKey: key) }
            switch end {
            case "logout": XCTAssertEqual(manager.queueAtQuit(stopsOwn: true, defaults: defaults) {}, .terminateLater)
            case "quit": manager.stopOwn(goOnLater: false, defaults: defaults) {}
            case "update": manager.stopForUpdate(defaults: defaults) {}
            default: break
            }
            let data = try XCTUnwrap(defaults.data(forKey: key))
            XCTAssertFalse(String(decoding: data, as: UTF8.self).contains("s3cret"), end)

            let next = DownloadManager()
            next.showNotifications = false
            next.kgetBinaryPath = { nil }
            next.resumeAfterUpdate(defaults: defaults)
            XCTAssertEqual(next.downloads.map(\.status), [.failed, .failed, .failed, .failed, .paused], end)
            XCTAssertEqual(next.downloads.map(\.linkSecretRemoved), [true, true, false, true, false])
            XCTAssertEqual(next.downloads.last?.url, links.last?.0)
            next.retryDownload(next.downloads[0])
            XCTAssertEqual(next.needsLinkFor, "a.bin", "asks for the link")
            // The app ends again, in any way: all are still there, and ask again.
            for quits in [false, true] {
                let last = DownloadManager()
                last.showNotifications = false
                last.kgetBinaryPath = { nil }
                last.resumeAfterUpdate(defaults: defaults)
                XCTAssertEqual(last.downloads.map(\.status), [.failed, .failed, .failed, .failed, .paused], end)
                XCTAssertEqual(last.downloads.map(\.linkSecretRemoved), [true, true, false, true, false])
                XCTAssertEqual(last.downloads.filter { $0.error?.contains("Add the link again") == true }.count, 4)
                if quits { last.stopForUpdate(defaults: defaults) {} }
                let text = String(decoding: try XCTUnwrap(defaults.data(forKey: key)), as: UTF8.self)
                XCTAssertFalse(text.contains("s3cret"), end)
                XCTAssertFalse(text.contains("\"wasRunning\":true"), "they do not go on by themselves")
            }
            // Until the person removes them.
            let removed = DownloadManager()
            removed.showNotifications = false
            removed.kgetBinaryPath = { nil }
            removed.resumeAfterUpdate(defaults: defaults)
            removed.downloads.removeAll { !$0.asksForLink }
            XCTAssertTrue(removed.ownUnfinished.isEmpty, "nothing to ask about when quitting")
            XCTAssertEqual(removed.queueAtQuit(stopsOwn: true, defaults: defaults) {}, .terminateNow)
            let left = try XCTUnwrap(defaults.data(forKey: key))
            XCTAssertEqual(try JSONDecoder().decode([SavedDownload].self, from: left).count, 4)
            removed.downloads.removeAll()
            XCTAssertNil(defaults.data(forKey: key))
        }

        // Turned off in Settings, Privacy: the secret stays, a password does not.
        LinkSecrets.areHidden = false
        defer { LinkSecrets.areHidden = true }
        manager.downloads = []
        manager.resumeAfterUpdate(defaults: defaults)
        manager.downloads = [rows[0], rows[2]]
        let kept = try JSONDecoder().decode([SavedDownload].self, from: XCTUnwrap(defaults.data(forKey: key)))
        XCTAssertEqual(kept.map(\.url), [links[0].0, "https://example.com/c.bin"])
    }

    /// A kget that answers `config privacy --json` with `answer`.
    private func privacyKget(_ answer: String) throws -> String {
        let fake = dir.appendingPathComponent("privacy-kget")
        try "#!/bin/sh\necho \"$@\" >> '\(dir.path)/asked'\necho '\(answer)'\n".write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        return fake.path
    }

    private static let sure = #"{"v":1,"event":"privacy","hide_link_secrets":true,"link_secrets_cleaned":0,"setting_sure":true}"#

    /// As version 1.11.0 saved it, whole.
    private func oldList(_ link: String) -> Data {
        Data("""
        [{"id":"\(UUID().uuidString)","url":"\(link)","hadAccessData":false,"outputPath":"/x","fullFilePath":"/x/a.bin",
        "progress":5,"isISO":false,"isTorrent":false,"verifyIntegrity":false,"isAdvanced":false,"wasRunning":false}]
        """.utf8)
    }

    func testASecretInAnOlderListIsRemoved() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate"
        func saved() -> String { String(decoding: defaults.data(forKey: key) ?? Data(), as: UTF8.self) }
        let kget = try privacyKget(Self.sure)
        manager.kgetBinaryPath = { kget }
        defaults.set(oldList("https://example.com/a.bin?token=s3cret"), forKey: key)
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertTrue(waitUntil { !saved().contains("s3cret") })
        XCTAssertTrue(saved().contains("a.bin"))
        XCTAssertEqual(manager.downloads.map(\.url), ["https://example.com/a.bin?token=s3cret"], "goes on this once")
        XCTAssertEqual(manager.downloads.map(\.canResume), [true])
        XCTAssertEqual(text(dir.appendingPathComponent("asked")), "config privacy --json\n")

        // Nothing to clean: the engine is not asked.
        manager.downloads = []
        defaults.set(oldList("https://example.com/a.bin"), forKey: key)
        manager.resumeAfterUpdate(defaults: defaults)
        spin(0.3)
        XCTAssertEqual(text(dir.appendingPathComponent("asked")), "config privacy --json\n")
    }

    /// Cleaning has no way back: only with a clear answer of the engine.
    func testAnOlderListIsNotCleanedWithoutAClearAnswer() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate", link = "https://example.com/a.bin?token=s3cret"
        func saved() -> String { String(decoding: defaults.data(forKey: key) ?? Data(), as: UTF8.self) }
        /// What is in the file, whatever `defaults` has in memory.
        func onDisk() -> String {
            let data = NSDictionary(contentsOfFile: name + ".plist")?[key] as? Data
            return String(decoding: data ?? Data("nothing".utf8), as: UTF8.self)
        }
        func open(_ answer: String?) throws -> DownloadManager {
            let next = DownloadManager(), kget = try answer.map(privacyKget)
            next.showNotifications = false
            next.kgetBinaryPath = { kget }
            next.resumeAfterUpdate(defaults: defaults)
            return next
        }
        for answer in [nil, "", #"{"v":1,"event":"error","code":"error","message":"no","retryable":true}"#,
                       Self.sure.replacingOccurrences(of: #","setting_sure":true"#, with: ""),
                       Self.sure.replacingOccurrences(of: #""setting_sure":true"#, with: #""setting_sure":false"#),
                       Self.sure.replacingOccurrences(of: #""hide_link_secrets":true"#, with: #""hide_link_secrets":false"#)] {
            defaults.set(oldList(link), forKey: key)
            // Twice: what was kept whole is still whole the next time.
            for _ in 0..<2 {
                let app = try open(answer), what = answer ?? "no kget"
                spin(0.3)
                XCTAssertEqual(app.downloads.map(\.url), [link], what)
                XCTAssertEqual(app.downloads.map(\.canResume), [true])
                // A new one is saved without its secret all the same.
                app.downloads.append(Download(id: UUID(), url: "https://example.com/b.bin?token=n3w", outputPath: dir.path,
                                              fullFilePath: dir.path + "/b.bin", status: .paused, progress: 0, speed: "", eta: ""))
                XCTAssertTrue(saved().contains("s3cret"), what)
                XCTAssertTrue(saved().contains("b.bin"))
                XCTAssertFalse(saved().contains("n3w"), what)
                app.downloads.removeLast()
                let file = onDisk(), memory = saved()
                XCTAssertTrue(file.contains("a.bin"), "\(what)\nfile: \(file)")
                XCTAssertFalse(file.contains("b.bin") || memory.contains("b.bin"),
                               "\(what): b.bin was removed\nfile: \(file)\nin memory: \(memory)")
            }
            // Once it is sure: cleaned, as any older list.
            let before = saved(), file = onDisk(), app = try open(Self.sure)
            let opened = app.downloads.map { "\($0.id) \($0.filename)" }
            XCTAssertTrue(waitUntil { !saved().contains("s3cret") }, answer ?? "no kget")
            XCTAssertTrue(saved().contains("a.bin"))
            XCTAssertEqual(app.downloads.count, 1, """
                \(answer ?? "no kget")
                saved before: \(before)
                file before: \(file)
                rows when opened: \(opened)
                rows now: \(app.downloads.map { "\($0.id) \($0.filename)" })
                saved now: \(saved())
                """)
        }
    }

    /// The engine may answer late: what was removed meanwhile stays removed.
    func testALateAnswerAboutAnOlderListBringsNoRemovedRowBack() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate", go = dir.appendingPathComponent("go")
        let fake = dir.appendingPathComponent("late-kget")
        try "#!/bin/sh\nuntil [ -e '\(go.path)' ] || ! kill -0 $PPID; do sleep 0.02; done\necho '\(Self.sure)'\n"
            .write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        func saved() throws -> [String] {
            guard let data = defaults.data(forKey: key) else { return [] }
            return try JSONDecoder().decode([SavedDownload].self, from: data).map(\.url)
        }
        let a = "https://example.com/a.bin?token=s3cret", b = "https://example.com/b.bin?token=s3cret"
        let lists = try [a, b].map { try XCTUnwrap(JSONSerialization.jsonObject(with: oldList($0)) as? [Any]) }
        defaults.set(try JSONSerialization.data(withJSONObject: lists.flatMap { $0 }), forKey: key)
        manager.kgetBinaryPath = { fake.path }
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(try saved(), [a, b])

        manager.deleteDownload(try XCTUnwrap(manager.downloads.first { $0.url == b }))
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        XCTAssertEqual(try saved(), [a], "removed at once, with the question pending")

        try Data().write(to: go)
        XCTAssertTrue(waitUntil { (try? saved().contains { $0.contains("s3cret") }) == false })
        XCTAssertEqual(try saved().count, 1)
        XCTAssertEqual(try saved().first?.contains("a.bin"), true)
        XCTAssertEqual(manager.downloads.map(\.url), [a])
        let next = DownloadManager()
        next.kgetBinaryPath = { nil }
        next.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(next.downloads.count, 1)
    }

    /// The recording is on the disk: only going on needs the link.
    func testAPausedRecordingOfALinkWithASecretCanBeOpenedAfterTheAppOpensAgain() throws {
        let id = try pausedRecording(kept: "")
        manager.downloads[0].url = "https://example.com/live?token=s3cret"
        manager.downloads[0].engineURL = "https://example.com/live?token=***"
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        for _ in 0..<2 {
            var stopped = false
            manager.stopOwn(goOnLater: true, defaults: defaults) { stopped = true }
            XCTAssertTrue(waitUntil { stopped })
            let data = try XCTUnwrap(defaults.data(forKey: "downloadsToResumeAfterUpdate"))
            XCTAssertFalse(String(decoding: data, as: UTF8.self).contains("s3cret"))
            manager.downloads = []
            manager.resumeAfterUpdate(defaults: defaults)
            XCTAssertEqual(manager.downloads.map(\.status), [.paused])
            XCTAssertEqual(download(id).filename, "rec1.mp4")
            XCTAssertTrue(download(id).canOpenFile)
            XCTAssertNil(download(id).error)

            manager.needsLinkFor = nil
            manager.resumeDownload(download(id))
            XCTAssertEqual(manager.needsLinkFor, "rec1.mp4", "asks for the link")
            spin(0.3)
            XCTAssertEqual(status(id), .paused, "never starts without it")
        }
        XCTAssertFalse(has("rec2.part"))
    }

    /// Until the engine gave its form of a link, any query may hold a secret.
    func testALinkTheEngineDidNotSeeYetIsAskedForAgain() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate", link = "https://www.youtube.com/watch?v=abc"
        func reopened(_ kget: String? = nil) -> DownloadManager {
            let next = DownloadManager()
            next.showNotifications = false
            next.kgetBinaryPath = { kget }
            next.resumeAfterUpdate(defaults: defaults)
            return next
        }
        func assertAsks(_ app: DownloadManager, line: UInt = #line) {
            XCTAssertEqual(app.downloads.map(\.status), [.failed], line: line)
            XCTAssertEqual(app.downloads.first?.shownURL, "https://www.youtube.com/watch?…", line: line)
            XCTAssertEqual(app.downloads.first?.error?.contains("Add the link again"), true, line: line)
            app.downloads.first.map(app.retryDownload)
            XCTAssertNotNil(app.needsLinkFor, line: line)
        }
        // Paused before its `started`.
        manager.resumeAfterUpdate(defaults: defaults)
        manager.downloads = [Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/watch",
                                      status: .paused, progress: 0, speed: "", eta: "")]
        assertAsks(reopened())

        // In a list of 1.11.0: whole the first time, and asked for the next
        // one if it did not go on meanwhile.
        defaults.set(oldList(link), forKey: key)
        let kget = try privacyKget(Self.sure)
        let first = reopened(kget)
        XCTAssertTrue(waitUntil { !String(decoding: defaults.data(forKey: key) ?? Data(), as: UTF8.self).contains("v=abc") })
        XCTAssertEqual(first.downloads.map(\.url), [link])
        XCTAssertEqual(first.downloads.map(\.canResume), [true])
        assertAsks(reopened())
    }

    private func text(_ file: URL) -> String { (try? String(contentsOf: file, encoding: .utf8)) ?? "" }

    func testDownloadsSavedByAnOlderVersionComeBack() throws {
        let name = dir.appendingPathComponent("preferences").path, defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let old = """
        [{"id":"\(UUID().uuidString)","url":"https://example.com/a.bin","hadAccessData":false,"outputPath":"\(dir.path)",
          "fullFilePath":"\(dir.path)/a.bin","progress":40,"isISO":false,"isTorrent":false,"verifyIntegrity":false,
          "isAdvanced":true,"wasRunning":false}]
        """
        defaults.set(Data(old.utf8), forKey: "downloadsToResumeAfterUpdate")
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(manager.downloads.map(\.filename), ["a.bin"])
        XCTAssertEqual(manager.downloads.map(\.status), [.paused])
        XCTAssertEqual(manager.downloads.first?.progress, 40)
        XCTAssertEqual(manager.downloads.first?.canOpenFile, false)
    }

    /// The engine does not say the file is only of this download.
    func testDeletingAStoppedRecordingTheEngineDoesNotVouchForKeepsItAndSaysWhy() throws {
        for (kept, cancels) in [("", false), (#","kept_existing":null"#, true)] {
            let id = try pausedRecording(kept: kept)
            if cancels {
                manager.cancelDownload(download(id))
                XCTAssertTrue(waitUntil { self.status(id) == .cancelled })
            }
            manager.deleteDownload(download(id), deleteFile: true)
            XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
            XCTAssertTrue(has("rec1.mp4"))
            XCTAssertEqual(manager.fileNotice, "“rec1.mp4” was not deleted, because it is the recording of a live stream "
                + "that was stopped. You can delete it in Finder.")
            manager.fileNotice = nil
            try FileManager.default.removeItem(at: dir.appendingPathComponent("rec1.mp4"))
        }
    }

    func testOtherFilesLeftInPlaceKeepTheirMessage() throws {
        let file = dir.appendingPathComponent("a.mp4")
        try Data("mine".utf8).write(to: file)
        let old = "“a.mp4” was not deleted, because it may not come only from this download. You can delete it in Finder."
        let ended: [(protocol: String, status: DownloadStatus, kept: String)] = [
            ("video", .completed, ""), ("http", .paused, ""), ("http", .cancelled, ""),
            ("video", .paused, #","kept_existing":true"#), ("video", .cancelled, #","kept_existing":true"#),
        ]
        for end in ended {
            var row = manager.createDownload(url: "https://example.com/a.mp4", outputPath: dir.path, advanced: false)
            for line in [#"{"v":1,"event":"started","url":"x","protocol":"\#(end.protocol)"}"#,
                         #"{"v":1,"event":"saved","path":"\#(file.path)","bytes":4\#(end.kept)}"#] {
                DownloadManager.apply(try XCTUnwrap(KEvent(line: line)), to: &row)
            }
            row.status = end.status
            manager.downloads = [row]
            manager.deleteDownload(row, deleteFile: true)
            XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
            XCTAssertEqual(manager.fileNotice, old, "\(end)")
            XCTAssertTrue(has("a.mp4"), "\(end)")
            manager.fileNotice = nil
        }
    }

    /// The same events from the daemon, and its snapshot after a resume.
    func testAJobOfTheQueueForgetsTheEarlierRecordingToo() throws {
        let link = "https://www.youtube.com/watch?v=live"
        func snapshot(_ state: String, _ path: String?) -> [String: Any] {
            ["id": 7, "state": state, "protocol": "video", "path": path as Any? ?? NSNull(),
             "job": ["url": link, "output": dir.path + "/"]]
        }
        let recording = dir.appendingPathComponent("rec1.mp4").path
        manager.showJob(snapshot("paused", recording))
        XCTAssertEqual(manager.downloads[0].filename, "rec1.mp4")
        manager.showJob(snapshot("running", nil))
        XCTAssertEqual(manager.downloads[0].filename, "watch")

        manager.showJob(snapshot("paused", recording))
        var row = manager.downloads[0]
        DownloadManager.apply(try XCTUnwrap(KEvent(line: #"{"v":1,"event":"started","url":"x","protocol":"video"}"#)), to: &row)
        XCTAssertEqual(row.filename, "watch")
        XCTAssertEqual(row.downloadedSize, "")
    }

    /// The path of the row is where a download that is not a video continues.
    func testANewStartOfAnotherDownloadKeepsItsFile() {
        var row = manager.createDownload(url: "https://example.com/a.zip", outputPath: dir.path, advanced: false)
        for line in [#"{"v":1,"event":"saved","path":"/x/a (1).zip","bytes":2048,"kept_existing":false}"#,
                     #"{"v":1,"event":"started","url":"x","protocol":"http"}"#] {
            DownloadManager.apply(KEvent(line: line)!, to: &row)
        }
        XCTAssertEqual(row.fullFilePath, "/x/a (1).zip")
        XCTAssertNil(row.savedFile)
    }
}
