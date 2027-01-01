import SwiftUI
import XCTest
@testable import KGet

/// UpdateManager against a fake kget-bin that speaks the protocol of
/// src/app_update.rs. The real one is tested in tests/app_update_tests.rs.
final class UpdateManagerTests: KGetTestCase {
    private var dir: URL!
    private var suite: String!
    private var defaults: UserDefaults!
    private var updates: UpdateManager!
    private var quits = 0

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("kget-update-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        setenv("KGET_CONFIG_DIR", dir.appendingPathComponent("config").path, 1)
        suite = dir.appendingPathComponent("preferences").path
        defaults = UserDefaults(suiteName: suite)
        quits = 0
        updates = makeManager()
    }

    override func tearDownWithError() throws {
        updates = nil // closes the updater's stdin, which ends it
        defaults.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: dir)
    }

    private func makeManager(version: String = "1.0.0") -> UpdateManager {
        let manager = UpdateManager(defaults: defaults, currentVersion: version)
        manager.binary = { [dir] in dir!.appendingPathComponent("kget-bin") }
        manager.quit = { [weak self] in self?.quits += 1 }
        return manager
    }

    private static let found = #"echo '{"v":1,"event":"update","current":"1.0.0","latest":"2.0.0","newer":true,"url":"https://example.com/v2"}'"#
    private static let ready = #"echo '{"v":1,"event":"update_ready","version":"2.0.0"}'"#

    /// Condition of every loop in a fake kget-bin: the test runner is there.
    /// An interrupted run does not reach tearDown, which removes the files.
    private static let testsRun = "kill -0 $PPID 2>/dev/null"

    /// A kget-bin that records its arguments and runs `check` or `update`.
    private func fake(check: String = found, update: String = "") throws {
        let file = dir.appendingPathComponent("kget-bin")
        try """
        #!/bin/sh
        cd '\(dir.path)'
        echo "$@" >> args
        if [ "$1" = --check-update ]; then
        \(check)
        exit
        fi
        \(update)
        """.write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
    }

    private func text(_ name: String) -> String {
        (try? String(contentsOf: dir.appendingPathComponent(name), encoding: .utf8)) ?? ""
    }

    private func wait(_ what: String, _ condition: () -> Bool) {
        let end = Date().addingTimeInterval(10)
        while Date() < end, !condition() { RunLoop.main.run(until: Date().addingTimeInterval(0.01)) }
        XCTAssertTrue(condition(), "\(what); state: \(updates.state)")
    }

    private func waitFor(_ state: UpdateManager.State) { wait("waiting for \(state)") { updates.state == state } }

    private func isFailed() -> Bool {
        if case .failed = updates.state { return true }
        return false
    }

    /// A notice must not make the content taller than the window: what is too
    /// much goes up, under the title bar, where its buttons get no clicks.
    func testANoticeDoesNotPushTheWindowContentUp() throws {
        let downloads = DownloadManager()
        let window = NSWindow(contentRect: NSRect(x: -5000, y: 0, width: 720, height: 552),
                              styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(rootView: ContentView().environmentObject(downloads).environmentObject(updates!))
        func split(_ view: NSView) -> NSView? {
            view is NSSplitView ? view : view.subviews.lazy.compactMap(split).first
        }
        func check(_ notice: String) throws {
            RunLoop.main.run(until: Date().addingTimeInterval(0.5))
            window.contentView!.layoutSubtreeIfNeeded()
            let content = try XCTUnwrap(split(window.contentView!))
            XCTAssertLessThanOrEqual(content.frame.height, window.frame.height, notice)
        }
        try check("none")
        downloads.queueError = "The download queue did not stop, so it was not restarted. Try again in a moment."
        try check("queue")
        downloads.queueError = nil
        updates.check() // there is no kget-bin
        XCTAssertNotNil(updates.noticeText)
        XCTAssertTrue(updates.showsNotice(with: .error("x")), "a failure shows also with a queue problem")
        try check("update")
    }

    func testACheckThatWasAskedForAnswersAlsoWithAQueueProblem() throws {
        let downloads = DownloadManager()
        downloads.queueError = "x"
        XCTAssertEqual(downloads.queueProblem, .error("x"))
        let upToDate = #"echo '{"v":1,"event":"update","current":"1.0.0","latest":"1.0.0","newer":false}'"#
        try fake(check: upToDate)
        updates.check()
        waitFor(.upToDate)
        XCTAssertTrue(updates.showsNotice(with: downloads.queueProblem))

        // Asked for while the check of the opening still runs.
        try fake(check: "while [ ! -e go ] && [ -e args ] && \(Self.testsRun); do sleep 0.05; done; \(upToDate)")
        updates = makeManager()
        updates.check(quietly: true)
        updates.check()
        FileManager.default.createFile(atPath: dir.appendingPathComponent("go").path, contents: nil)
        waitFor(.upToDate)
        XCTAssertTrue(updates.showsNotice(with: downloads.queueProblem))
    }

    func testNewsWaitOnlyForAQueueThatDoesNotWork() throws {
        try fake()
        updates.check(quietly: true)
        waitFor(.available(version: "2.0.0"))
        for problem in [nil, .old(version: "1.9.3"), .noTorrent] as [QueueProblem?] {
            XCTAssertTrue(updates.showsNotice(with: problem), "\(String(describing: problem))")
        }
        for problem in [.unavailable("x"), .error("x")] as [QueueProblem] {
            XCTAssertFalse(updates.showsNotice(with: problem), "\(problem)")
        }
    }

    func testNothingIsDownloadedBeforeTheClickAndTheAppQuitsOnlyAfterRestart() throws {
        try fake(update: """
        \(Self.found)
        echo '{"v":1,"event":"progress","bytes":50,"total":100,"percent":50.0,"speed_bps":1,"eta_secs":1,"progress":0.5}'
        while [ ! -e go ] && [ -e args ] && \(Self.testsRun); do sleep 0.05; done
        \(Self.ready)
        read line; echo "$line" > answer
        while [ ! -e end ] && [ -e args ] && \(Self.testsRun); do sleep 0.05; done
        """)
        updates.check()
        waitFor(.available(version: "2.0.0"))
        XCTAssertEqual(updates.releasePage.absoluteString, "https://example.com/v2")
        XCTAssertEqual(text("args"), "--check-update --jsonl\n")

        updates.update()
        waitFor(.downloading(version: "2.0.0", fraction: 0.5))
        XCTAssertTrue(updates.showsNotice(with: .error("x")))
        FileManager.default.createFile(atPath: dir.appendingPathComponent("go").path, contents: nil)
        waitFor(.ready(version: "2.0.0"))
        XCTAssertTrue(text("args").contains("--wait-pid \(ProcessInfo.processInfo.processIdentifier)"))
        XCTAssertEqual(quits, 0)

        updates.restart(DownloadManager())
        wait("the app never quit") { quits == 1 }
        wait("no answer") { text("answer") == "install\n" }
        FileManager.default.createFile(atPath: dir.appendingPathComponent("end").path, contents: nil)
    }

    func testAFailedDownloadShowsTheEnginesMessageAndCanBeTriedAgain() throws {
        try fake(update: #"echo '{"v":1,"event":"error","code":"update_failed","message":"bad sum","retryable":true}'; exit 1"#)
        updates.check()
        waitFor(.available(version: "2.0.0"))
        updates.update()
        waitFor(.failed("bad sum"))
        try fake(update: "\(Self.found)\n\(Self.ready)\nread line")
        updates.tryAgain()
        waitFor(.ready(version: "2.0.0"))
    }

    func testTryAgainAfterAFailedCheckDownloadsNothing() throws {
        try fake(check: #"echo '{"v":1,"event":"error","code":"update_check_failed","message":"offline","retryable":true}'; exit 1"#)
        updates.check()
        waitFor(.failed("offline"))
        try fake()
        updates.tryAgain()
        waitFor(.available(version: "2.0.0"))
        XCTAssertFalse(text("args").contains("--wait-pid"))
    }

    func testAnUpdaterThatDiesBeforeTheRestartIsReported() throws {
        try fake(update: "\(Self.ready)\nsleep 0.2")
        updates.check()
        waitFor(.available(version: "2.0.0"))
        updates.update()
        wait("not reported") { isFailed() }
        updates.restart(DownloadManager())
        XCTAssertEqual(quits, 0)
    }

    func testAnAutomaticCheckRunsOnceADayAndIsSilentWhenItFails() throws {
        try fake(check: #"echo '{"v":1,"event":"error","code":"update_check_failed","message":"offline","retryable":true}'; exit 1"#)
        let now = Date()
        updates.appOpened(now: now)
        XCTAssertEqual(updates.state, .checking)
        waitFor(.idle)

        // A failed check does not count as today's.
        try fake()
        updates.appOpened(now: now)
        waitFor(.available(version: "2.0.0"))

        let later = makeManager()
        later.appOpened(now: now.addingTimeInterval(3600))
        XCTAssertEqual(later.state, .idle)
        later.appOpened(now: now.addingTimeInterval(90_000))
        XCTAssertEqual(later.state, .checking)

        let off = makeManager()
        off.checksAutomatically = false
        off.appOpened(now: now.addingTimeInterval(200_000))
        XCTAssertEqual(off.state, .idle)
        XCTAssertFalse(makeManager().checksAutomatically)
    }

    func testSaysAfterTheRestartWhenTheUpdateDidNotHappen() {
        defaults.set("2.0.0", forKey: "updatingToVersion")
        updates.appOpened()
        XCTAssertTrue(isFailed())

        defaults.set("2.0.0", forKey: "updatingToVersion")
        let new = makeManager(version: "2.0.0")
        new.checksAutomatically = false
        new.appOpened()
        XCTAssertEqual(new.state, .updated(version: "2.0.0"))
    }

    func testSaysOnceThatTheAppWasUpdated() {
        func open(_ version: String) -> UpdateManager {
            let manager = makeManager(version: version)
            manager.checksAutomatically = false
            manager.appOpened()
            return manager
        }
        XCTAssertEqual(open("1.9.3").state, .idle, "KGet is new here")
        let new = open("1.10.0")
        XCTAssertEqual(new.noticeText, "KGet was updated to 1.10.0.")
        new.putOff()
        XCTAssertEqual(new.state, .idle)
        XCTAssertEqual(open("1.10.0").state, .idle)
        XCTAssertEqual(open("1.9.3").state, .idle, "an older version was installed")

        // Up to 1.9 only the place of the windows tells that KGet was here.
        defaults.removeObject(forKey: "lastOpenedVersion")
        defaults.set("0 0 900 552", forKey: "NSWindow Frame main")
        XCTAssertEqual(open("1.10.0").state, .updated(version: "1.10.0"))
    }

    func testAccessDataIsNotSaved() throws {
        func manager() -> DownloadManager {
            let manager = DownloadManager()
            manager.showNotifications = false
            manager.kgetBinaryPath = { nil }
            return manager
        }
        let old = manager()
        let links = ["https://me:s3cret@example.com/a.bin", "ftp://me:p@s3cret@example.com/b.bin",
                     "https://s3cret@example.com/c.bin", "sftp://me@example.com/d.bin",
                     "https://example.com/a:b@c.bin"]
        for link in links {
            var download = Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/x",
                                    status: .paused, progress: 40, speed: "", eta: "")
            download.isAdvanced = true
            old.downloads.append(download)
        }
        var done = false
        old.stopForUpdate(defaults: defaults) { done = true }
        wait("never stopped") { done }
        let data = try XCTUnwrap(defaults.data(forKey: "downloadsToResumeAfterUpdate"))
        XCTAssertFalse(String(decoding: data, as: UTF8.self).contains("s3cret"))

        let new = manager()
        new.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(new.downloads.map(\.url), ["https://example.com/a.bin", "ftp://me@example.com/b.bin",
                                                  "https://example.com/c.bin", links[3], links[4]])
        XCTAssertEqual(new.downloads.map(\.status), [.failed, .failed, .failed, .paused, .paused])
        XCTAssertNotNil(new.downloads[0].error)

        // The update stopped with the app open: nothing is lost.
        old.stopForUpdate(defaults: defaults) {}
        old.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(old.downloads.map(\.url), links)
        XCTAssertEqual(Set(old.downloads.map(\.status)), [.paused])
    }

    func testRunningDownloadsStopForTheRestartAndGoOnAfterIt() throws {
        let kget = dir.appendingPathComponent("fake-kget")
        try """
        #!/bin/sh
        trap 'sleep 0.3; echo stopped >> "\(dir.path)/runs"; exit 130' INT
        echo "run $@" >> "\(dir.path)/runs"
        while [ -e "$0" ] && \(Self.testsRun); do sleep 0.05; done
        """.write(to: kget, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: kget.path)
        func manager() -> DownloadManager {
            let manager = DownloadManager()
            manager.showNotifications = false
            manager.kgetBinaryPath = { kget.path }
            return manager
        }
        let old = manager()
        XCTAssertTrue(old.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
        wait("never ran") { text("runs").contains("run ") }
        XCTAssertEqual(old.interruptedByRestart, 1)

        var stopped = false
        old.stopForUpdate(defaults: defaults) { stopped = true }
        XCTAssertFalse(stopped)
        wait("never stopped") { stopped }
        XCTAssertTrue(text("runs").hasSuffix("stopped\n"), "went on before kget saved its state")

        let new = manager()
        new.resumeAfterUpdate(defaults: defaults)
        wait("not resumed") { text("runs").components(separatedBy: "run ").count == 3 }
        XCTAssertEqual(new.downloads.map(\.url), ["https://example.com/a.bin"])
        XCTAssertTrue(text("runs").components(separatedBy: "\n").contains { $0.hasPrefix("run ") && $0.contains(" -c") },
                      "started again from zero: \(text("runs"))")
        let again = manager()
        again.resumeAfterUpdate(defaults: defaults)
        XCTAssertTrue(again.downloads.isEmpty, "saved downloads come back only once")
        new.downloads.forEach(new.cancelDownload)
        wait("still running") { text("runs").components(separatedBy: "stopped").count == 3 }
    }

    /// Downloads that run in the app cannot go on without it.
    func testQuittingStopsTheAppsOwnDownloadsAndKeepsThemForLater() throws {
        let key = "downloadsToResumeAfterUpdate"
        defer { UserDefaults.standard.removeObject(forKey: key) }
        let kget = dir.appendingPathComponent("fake-kget")
        try """
        #!/bin/sh
        trap 'exit 130' INT
        echo "run $@" >> "\(dir.path)/runs"
        while [ -e "$0" ] && \(Self.testsRun); do sleep 0.05; done
        """.write(to: kget, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: kget.path)
        for (choice, runsAgain) in [(QuitChoice.pause, false), (.goOn, true)] {
            try? FileManager.default.removeItem(at: dir.appendingPathComponent("runs"))
            let old = DownloadManager(), new = DownloadManager()
            for manager in [old, new] {
                manager.showNotifications = false
                manager.kgetBinaryPath = { kget.path }
            }
            XCTAssertTrue(old.startDownload(url: "https://example.com/a.bin", outputPath: dir.path, advanced: false))
            wait("never ran") { text("runs").contains("run ") }
            let person = FakePerson(choice)
            XCTAssertTrue(old.quit(asking: person))
            XCTAssertEqual(person.asked, ["0 1"])
            XCTAssertEqual(old.downloads.map(\.status), [.paused])

            new.resumeAfterUpdate()
            XCTAssertEqual(new.downloads.map(\.url), ["https://example.com/a.bin"])
            if runsAgain {
                wait("not resumed") { text("runs").components(separatedBy: "run ").count == 3 }
                new.downloads.forEach(new.cancelDownload)
            } else {
                RunLoop.main.run(until: Date().addingTimeInterval(0.3))
                XCTAssertEqual(new.downloads.map(\.status), [.paused])
                // Quitting again without resuming it: no question, still there.
                XCTAssertTrue(new.quit(asking: person))
                XCTAssertEqual(person.asked, ["0 1"])
                let again = DownloadManager()
                again.resumeAfterUpdate()
                XCTAssertEqual(again.downloads.map(\.url), ["https://example.com/a.bin"])
                XCTAssertEqual(again.downloads.map(\.status), [.paused])
            }
        }
    }

    func testNoPasswordIsWrittenWithTheDownloadsToResume() throws {
        let name = dir.appendingPathComponent("other-preferences").path
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let manager = DownloadManager()
        for link in ["https://me:marked@example.com/a", "https://me:marked/pw@example.com/a", "ftp://me:marked?pw@example.com/a",
                     "ftp://me@site.com:marked@example.com/a", "sftp://me@site.com:marked@pw@example.com:22/a"] {
            manager.downloads.append(Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/a",
                                              status: .paused, progress: 1, speed: "", eta: ""))
        }
        manager.stopForUpdate(defaults: defaults) {}
        let values = try XCTUnwrap(defaults.persistentDomain(forName: name)).values.compactMap { $0 as? Data }
        let written = values.map { String(decoding: $0, as: UTF8.self) }.joined()
        XCTAssertTrue(written.contains("example.com"), written)
        XCTAssertFalse(written.contains("marked"), written)
    }

    func testTheQuestionCountsTheAppsDownloadsWithSignInDetails() {
        let manager = DownloadManager()
        for link in ["https://me:pw@example.com/a.bin", "ftp://me@site.com:pw@example.com/a.bin", "ftp://me@example.com:21/b.bin"] {
            manager.downloads.append(Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/x",
                                              status: .downloading, progress: 1, speed: "", eta: ""))
        }
        let person = FakePerson(.cancel)
        XCTAssertFalse(manager.quit(asking: person))
        XCTAssertEqual(person.asked, ["0 3 sign-in 2"])
    }
}
