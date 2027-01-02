import XCTest
@testable import KGet

/// The app's list against a real `kget daemon`, given by KGET_TEST_BIN (CI
/// builds it; without it these tests are skipped). Everything lives in a
/// temporary folder: the person's queue and settings are never touched.
final class DaemonQueueTests: KGetTestCase {
    private var dir: URL!
    private var binary = ""
    private var manager: DownloadManager!
    private var server: Process?
    private var port = 0

    /// First lines of every Python helper: it ends when the test runner is
    /// gone, and the daemon of the test's folder with it. An interrupted run
    /// does not reach tearDown.
    private static let endsWithTheTests = """
    import os, threading, time
    def watch():
        while os.getppid() != 1: time.sleep(0.5)
        try:
            pid = int(open(os.environ["KGET_CONFIG_DIR"] + "/daemon.pid").read())
            if pid > 1: os.kill(pid, 9) # -1 would be every process of the person
        except (OSError, ValueError): pass
        os._exit(0)
    threading.Thread(target=watch, daemon=True).start()

    """

    /// Sends 1 MB in about 4 s, and honours Range so a paused job continues.
    private static let slowServer = """
    import http.server, os, socketserver, time
    DATA = bytes(range(256)) * 4096
    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *a): pass
        def head(self):
            if "missing" in self.path:
                self.send_response(404); self.send_header("Content-Length", "0"); self.end_headers(); return None
            r = self.headers.get("Range"); start, end = 0, len(DATA) - 1
            if r:
                a, b = r.split("=")[1].split("-"); start = int(a); end = int(b) if b else end
            self.send_response(206 if r else 200)
            if r: self.send_header("Content-Range", "bytes %d-%d/%d" % (start, end, len(DATA)))
            self.send_header("Accept-Ranges", "bytes"); self.send_header("Content-Length", str(end + 1 - start))
            self.end_headers(); return DATA[start:end + 1]
        def do_HEAD(self): self.head()
        def do_GET(self):
            with open(os.environ["KGET_CONFIG_DIR"] + "/referers", "a") as f:
                f.write("%s %s\\n" % (self.path, self.headers.get("Referer")))
            body = self.head()
            if body is None: return
            step = len(body) if "fast" in self.path else 16384
            try:
                for i in range(0, len(body), step):
                    self.wfile.write(body[i:i + step]); self.wfile.flush()
                    if step == 16384: time.sleep(0.06)
            except OSError: self.close_connection = True
    class S(http.server.ThreadingHTTPServer):
        # HTTPServer looks up the machine's name here: 30 s on CI's Macs.
        def server_bind(self):
            socketserver.TCPServer.server_bind(self); self.server_name, self.server_port = self.server_address
    s = S(("127.0.0.1", 0), H)
    print(s.server_address[1], flush=True); s.serve_forever()
    """

    override func setUpWithError() throws {
        // Short: a socket path has at most 103 bytes.
        dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("kq\(UUID().uuidString.prefix(8))")
        let downloads = dir.appendingPathComponent("dl")
        try FileManager.default.createDirectory(at: downloads, withIntermediateDirectories: true)
        for name in ["KGET_CONFIG_DIR", "KGET_RUNTIME_DIR"] { setenv(name, dir.path, 1) }
        setenv("KGET_KEYCHAIN", "off", 1)
        let config = ["daemon": ["download_dir": downloads.path]]
        try JSONSerialization.data(withJSONObject: config).write(to: dir.appendingPathComponent("config.json"))

        forgetSettings()
        manager = DownloadManager()
        manager.settingDelay = 0.05
        manager.showNotifications = false // it aborts outside an app bundle
        manager.queue.retryInterval = 0.2
    }

    override func tearDownWithError() throws {
        manager.queue.disconnect()
        // XCTest keeps this object until the suite ends: a change the manager
        // still has to write would go to the folder of a later test.
        manager = nil
        if let pid = daemonPid() { kill(pid, SIGCONT); kill(pid, SIGKILL) }
        server?.terminate()
        unsetenv("KGET_RUNTIME_DIR")
        forgetSettings()
        try? FileManager.default.removeItem(at: dir)
    }

    // MARK: - Helpers

    /// The preferences are those of the test runner, not of the app.
    private func forgetSettings() {
        SharedSetting.allCases.forEach { $0.sync = nil }
        for key in ["defaultDownloadPath", "speedLimitKBPerSecond", "ytdlpPath", "autoReferer", "hideLinkSecrets"] {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    private func config() throws -> [String: Any] {
        let data = try Data(contentsOf: dir.appendingPathComponent("config.json"))
        return try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    }

    private func write(config: [String: Any]) throws {
        try JSONSerialization.data(withJSONObject: config).write(to: dir.appendingPathComponent("config.json"))
    }

    private func isSaved(_ setting: SharedSetting) -> Bool {
        waitUntil { setting.sync == .saved }
    }

    private func newFolder(_ name: String) throws -> URL {
        let folder = dir.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder
    }

    /// A stand-in for kget that answers `config set` with `line`.
    private func useFake(_ line: String) throws {
        let file = dir.appendingPathComponent("fake")
        try "#!/bin/sh\necho \"$@\" >> '\(dir.path)/calls'\necho '\(line)'\n".write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        manager.kgetBinaryPath = { file.path }
    }

    private func useRealDaemon() throws {
        guard let path = ProcessInfo.processInfo.environment["KGET_TEST_BIN"] else {
            throw XCTSkip("set KGET_TEST_BIN to a kget binary to run the daemon tests")
        }
        binary = path
        manager.kgetBinaryPath = { path }
        let python = Process(), output = Pipe()
        python.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        python.arguments = ["python3", "-c", Self.endsWithTheTests + Self.slowServer]
        python.standardOutput = output
        try python.run()
        server = python
        let line = String(decoding: output.fileHandleForReading.availableData, as: UTF8.self)
        port = try XCTUnwrap(Int(line.trimmingCharacters(in: .whitespacesAndNewlines)))
    }

    private func connect() {
        manager.startQueue()
        XCTAssertTrue(waitUntil(30) { self.manager.queueState == .connected }, "\(manager.queueState)")
    }

    /// Only from the daemon's own pid file in this test's folder.
    private func daemonPid() -> pid_t? {
        (try? String(contentsOf: dir.appendingPathComponent("daemon.pid"), encoding: .utf8)).flatMap { pid_t($0) }
    }

    @discardableResult
    private func kget(_ arguments: String...) throws -> String {
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: binary)
        process.arguments = arguments
        process.standardOutput = output
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, "kget \(arguments)")
        return String(decoding: data, as: UTF8.self)
    }

    /// The state the daemon itself gives, through the command line.
    private func daemonState(_ job: UInt64) throws -> String? {
        let text = try kget("queue", "status", "\(job)", "--json")
        return (try JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any])?["state"] as? String
    }

    private func waitUntil(_ timeout: TimeInterval = 15, _ condition: () throws -> Bool) rethrows -> Bool {
        let end = Date().addingTimeInterval(timeout)
        while Date() < end {
            if try condition() { return true }
            RunLoop.main.run(until: Date().addingTimeInterval(0.01))
        }
        return try condition()
    }

    private func row(_ name: String) -> Download? {
        manager.downloads.first { $0.url.hasSuffix("/\(name)") }
    }

    /// Adds a link the way another program does, and waits for it to run here.
    private func add(_ name: String, until status: DownloadStatus = .downloading) throws -> Download {
        try kget("queue", "add", "http://127.0.0.1:\(port)/\(name)")
        XCTAssertTrue(waitUntil { self.row(name)?.status == status }, "\(String(describing: row(name)))")
        return try XCTUnwrap(row(name))
    }

    // MARK: - Tests

    func testAJobFromTheCommandLineShowsUpAndPausesResumesAndFinishes() throws {
        try useRealDaemon()
        connect()
        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        XCTAssertTrue(waitUntil { self.row("slow.bin")!.progress > 5 && !self.row("slow.bin")!.speed.isEmpty })
        XCTAssertEqual(manager.runningCount, 1)

        manager.pauseDownload(row("slow.bin")!)
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .paused })
        XCTAssertEqual(try daemonState(job), "paused")
        XCTAssertEqual(manager.runningCount, 0)

        manager.resumeDownload(row("slow.bin")!)
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .completed })
        XCTAssertEqual(try daemonState(job), "completed")
        let saved = dir.appendingPathComponent("dl/slow.bin")
        XCTAssertEqual(try Data(contentsOf: saved).count, 1 << 20)
        XCTAssertEqual(URL(fileURLWithPath: row("slow.bin")!.fullFilePath).resolvingSymlinksInPath(),
                       saved.resolvingSymlinksInPath())
        XCTAssertNil(manager.queueError)
    }

    func testAPauseFromTheCommandLineShowsInTheApp() throws {
        try useRealDaemon()
        connect()
        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        try kget("queue", "pause", "\(job)")
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .paused })
        XCTAssertNil(row("slow.bin")?.error)
    }

    func testCancelRetryAndDeleteOfARunningJob() throws {
        try useRealDaemon()
        connect()
        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        manager.cancelDownload(row("slow.bin")!)
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .cancelled })
        XCTAssertEqual(try daemonState(job), "cancelled")
        manager.retryDownload(row("slow.bin")!)
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .downloading })

        manager.deleteDownload(row("slow.bin")!, deleteFile: true)
        XCTAssertTrue(waitUntil { self.row("slow.bin") == nil })
        XCTAssertEqual(try kget("queue", "list", "--json").trimmingCharacters(in: .whitespacesAndNewlines), "[]")
    }

    func testAFailureShowsTheDaemonsErrorAndDeleteRemovesOnlyTheSavedFile() throws {
        try useRealDaemon()
        connect()
        let failed = try add("missing.bin", until: .failed)
        XCTAssertFalse(try XCTUnwrap(failed.error).isEmpty)

        _ = try add("fast.bin", until: .completed)
        let saved = dir.appendingPathComponent("dl/fast.bin"), other = dir.appendingPathComponent("dl/other")
        try Data("mine".utf8).write(to: other)
        XCTAssertTrue(FileManager.default.fileExists(atPath: saved.path))
        manager.deleteDownload(row("fast.bin")!, deleteFile: true)
        XCTAssertTrue(waitUntil { self.row("fast.bin") == nil })
        XCTAssertFalse(FileManager.default.fileExists(atPath: saved.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: other.path))

        manager.clearCompleted()
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
    }

    /// Another program writes to the file: its lock is held here.
    func testAFileThatAnotherDownloadSavesIsExplainedAndLeftAlone() throws {
        try useRealDaemon()
        connect()
        // The queue refuses this folder, so the download runs in the app.
        for (place, inQueue) in [(dir.appendingPathComponent("dl"), true), (try newFolder("own"), false)] {
            let name = "slow.bin", part = place.appendingPathComponent(name + ".part")
            try Data("theirs".utf8).write(to: part)
            let lock = open(place.path + "/.\(name).kget-lock", O_CREAT | O_RDWR | O_CLOEXEC, 0o644)
            XCTAssertEqual(flock(lock, LOCK_EX | LOCK_NB), 0)
            XCTAssertEqual(Darwin.write(lock, "4242", 4), 4)

            XCTAssertTrue(manager.startDownload(url: "http://127.0.0.1:\(port)/\(name)", outputPath: place.path, advanced: false))
            XCTAssertTrue(waitUntil { self.row(name)?.status == .failed }, "\(String(describing: row(name)))")
            XCTAssertEqual(row(name)?.queueJobId != nil, inQueue)
            XCTAssertEqual(row(name)?.shownError,
                           "Another download is already saving this file. Nothing was changed. Try again only if it stops before the end.")
            XCTAssertEqual(row(name)?.error?.contains("4242"), true, "the whole text, for Copy Error")
            _ = waitUntil(1) { self.row(name)?.status != .failed }
            XCTAssertEqual(row(name)?.status, .failed, "does not try again by itself")

            manager.deleteDownload(row(name)!, deleteFile: true)
            XCTAssertTrue(waitUntil { self.row(name) == nil })
            XCTAssertEqual(try String(contentsOf: part, encoding: .utf8), "theirs")
            XCTAssertNil(manager.fileNotice)

            // Refused again; the other one stopped; Retry downloads it.
            XCTAssertTrue(manager.startDownload(url: "http://127.0.0.1:\(port)/\(name)", outputPath: place.path, advanced: false))
            XCTAssertTrue(waitUntil { self.row(name)?.status == .failed })
            close(lock)
            try FileManager.default.removeItem(at: part)
            manager.retryDownload(row(name)!)
            XCTAssertTrue(waitUntil { self.row(name)?.status == .completed }, "\(String(describing: row(name)))")
            XCTAssertNil(row(name)?.shownError)
            XCTAssertEqual(try Data(contentsOf: place.appendingPathComponent(name)).count, 1 << 20)
            manager.deleteDownload(row(name)!)
            XCTAssertTrue(waitUntil { self.row(name) == nil })
        }
    }

    /// The app's old list follows the engine, whatever is wrong in config.json.
    func testAnOldListIsCleanedOnlyWhenTheEngineIsSure() throws {
        try useRealDaemon()
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let key = "downloadsToResumeAfterUpdate", file = dir.appendingPathComponent("config.json")
        func saved() -> String { String(decoding: defaults.data(forKey: key) ?? Data(), as: UTF8.self) }
        for (settings, cleans) in [("{", false), ("", false), (#"{"privacy": {"hide_link_secret": false}}"#, false),
                                   (#"{"privacy": {"hide_link_secrets": "false"}}"#, false),
                                   (#"{"privacy": {"hide_link_secrets": false}}"#, false),
                                   (#"{"privacy": {"hide_link_secrets": true}}"#, true), ("{}", true)] {
            manager.downloads = [] // first: it empties the saved list
            try Data(settings.utf8).write(to: file)
            defaults.set(Data("""
            [{"id":"\(UUID().uuidString)","url":"https://example.com/a.bin?token=s3cret","hadAccessData":false,
            "outputPath":"/x","fullFilePath":"/x/a.bin","progress":5,"isISO":false,"isTorrent":false,
            "verifyIntegrity":false,"isAdvanced":false,"wasRunning":false}]
            """.utf8), forKey: key)
            manager.resumeAfterUpdate(defaults: defaults)
            var answered = false
            manager.settingWrites.async { DispatchQueue.main.async { answered = true } } // after the question
            XCTAssertTrue(waitUntil { answered })
            XCTAssertEqual(saved().contains("s3cret"), !cleans, settings)
            XCTAssertTrue(saved().contains("a.bin"), settings)
            XCTAssertEqual(try String(contentsOf: file, encoding: .utf8), settings)
        }
    }

    /// After a crash its kget goes on, and then completes the file.
    func testResumeDoesNotTouchTheFileOfAKgetThatWasLeftRunning() throws {
        try useRealDaemon()
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let folder = try newFolder("own"), file = folder.appendingPathComponent("slow.bin")
        let link = "http://127.0.0.1:\(port)/slow.bin"
        let left = Process()
        left.executableURL = URL(fileURLWithPath: binary)
        left.arguments = ["--jsonl", "-O", file.path, "--", link]
        left.standardOutput = FileHandle.nullDevice
        let since = Date()
        try left.run()
        defer { left.terminate() }
        XCTAssertTrue(waitUntil { FileManager.default.fileExists(atPath: file.path + ".part") })
        let list = [SavedDownload(
            id: UUID(), url: link, hadAccessData: false, outputPath: folder.path, fullFilePath: file.path, progress: 0,
            isISO: false, isTorrent: false, verifyIntegrity: false, isAdvanced: false, expectedSHA256: nil,
            wasRunning: false, recording: nil, engineURL: link, secretRemoved: false,
            engineURLIsWhole: nil, runningSince: since)]
        defaults.set(try JSONEncoder().encode(list), forKey: "downloadsToResumeAfterUpdate")
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertEqual(row("slow.bin")?.status, .paused)

        manager.resumeDownload(row("slow.bin")!)
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .failed }, "\(String(describing: row("slow.bin")))")
        XCTAssertTrue(left.isRunning)
        XCTAssertEqual(row("slow.bin")?.shownError?.hasPrefix("Another download is already saving this file."), true)

        left.waitUntilExit()
        XCTAssertEqual(left.terminationStatus, 0)
        let whole = try Data(contentsOf: file)
        XCTAssertEqual(whole.count, 1 << 20)
        func number() throws -> Int? {
            try FileManager.default.attributesOfItem(atPath: file.path)[.systemFileNumber] as? Int
        }
        let before = try number()
        manager.retryDownload(row("slow.bin")!)
        _ = waitUntil(1) { self.row("slow.bin")?.status != .failed }
        XCTAssertEqual(row("slow.bin")?.status, .failed, "never Completed: the app did not see it end")
        XCTAssertEqual(row("slow.bin")?.error?.contains("is already in the folder"), true)
        XCTAssertEqual(try number(), before, "the same file")
        XCTAssertEqual(try Data(contentsOf: file), whole)
    }

    func testConnectsAgainAfterADisconnectWhileStarting() throws {
        try useRealDaemon()
        manager.startQueue()
        manager.queue.disconnect()
        connect()
        _ = try add("fast.bin", until: .completed)
    }

    func testDownloadsGoOnWithoutTheAppAndShowWhenItComesBack() throws {
        try useRealDaemon()
        connect()
        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        manager.queue.disconnect()
        XCTAssertTrue(try waitUntil { try self.daemonState(job) == "completed" })

        manager = DownloadManager()
        manager.showNotifications = false
        connect()
        XCTAssertEqual(row("slow.bin")?.status, .completed)
        XCTAssertEqual(row("slow.bin")?.queueJobId, job)
    }

    func testACrashedDaemonIsReportedAndStartsAgainWithItsDownloads() throws {
        try useRealDaemon()
        connect()
        _ = try add("slow.bin")
        kill(try XCTUnwrap(daemonPid()), SIGKILL)
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        XCTAssertEqual(row("slow.bin")?.status, .pending)
        XCTAssertEqual(manager.runningCount, 0)
        manager.pauseDownload(row("slow.bin")!)
        XCTAssertNotNil(manager.queueError)

        connect()
        XCTAssertTrue(waitUntil(20) { self.row("slow.bin")?.status == .completed })
        XCTAssertEqual(manager.downloads.count, 1)
    }

    func testADaemonOfAnotherProtocolVersionIsReportedAndSentNothingElse() throws {
        // Answers every request with version 99 and writes down its method.
        let other = """
        import json, os, socketserver, sys
        class H(socketserver.StreamRequestHandler):
            def handle(self):
                for line in self.rfile:
                    r = json.loads(line)
                    with open("methods", "a") as f: f.write(r["method"] + "\\n")
                    a = {"jsonrpc": "2.0", "id": r["id"], "result": {"protocol": 99, "version": "9.0.0"}}
                    self.wfile.write((json.dumps(a) + "\\n").encode())
        class S(socketserver.ThreadingMixIn, socketserver.UnixStreamServer): daemon_threads = True
        os.chdir(sys.argv[1])
        s = S("daemon.sock", H); print("ready", flush=True); s.serve_forever()
        """
        let python = Process(), output = Pipe()
        python.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        python.arguments = ["python3", "-c", Self.endsWithTheTests + other, dir.path]
        python.standardOutput = output
        try python.run()
        server = python
        XCTAssertFalse(output.fileHandleForReading.availableData.isEmpty, "the fake daemon did not start")

        manager.startQueue()
        XCTAssertTrue(waitUntil {
            if case .unavailable(let text) = self.manager.queueState { return text.contains("another version") }
            return false
        }, "\(manager.queueState)")
        let methods = try String(contentsOf: dir.appendingPathComponent("methods"), encoding: .utf8)
        XCTAssertEqual(Set(methods.split(separator: "\n")), ["version"])
    }

    func testAFrozenDaemonIsReportedAndNoticedWhenItAnswersAgain() throws {
        try useRealDaemon()
        connect()
        manager.queue.disconnect()
        let pid = try XCTUnwrap(daemonPid())
        kill(pid, SIGSTOP)
        manager.queue.replyTimeout = 0.5
        manager.startQueue()
        XCTAssertTrue(waitUntil {
            if case .unavailable(let text) = self.manager.queueState { return text.contains("not answering") }
            return false
        })
        manager.queue.replyTimeout = 10
        kill(pid, SIGCONT)
        XCTAssertTrue(waitUntil { self.manager.queueState == .connected })
    }

    func testADaemonThatCannotStartSaysWhy() throws {
        let fake = dir.appendingPathComponent("kget")
        try "#!/bin/sh\necho 'Error: disk is full' >&2\nexit 1\n".write(to: fake, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: fake.path)
        manager.kgetBinaryPath = { fake.path }
        manager.startQueue()
        XCTAssertTrue(waitUntil {
            if case .unavailable(let text) = self.manager.queueState { return text.contains("disk is full") }
            return false
        })

        manager.kgetBinaryPath = { nil }
        manager.startQueue()
        XCTAssertTrue(waitUntil {
            if case .unavailable(let text) = self.manager.queueState { return text.contains("Install KGet again") }
            return false
        })
    }

    func testDeletesOnlyAFileTheJobCreated() throws {
        let file = dir.appendingPathComponent("mine.bin")
        try Data("mine".utf8).write(to: file)
        func delete(_ path: Any, _ kept: Any?, state: String = "completed") -> String? {
            var snapshot: [String: Any] = ["state": state, "path": path]
            snapshot["kept_existing"] = kept
            return DownloadManager.deleteSavedFile(of: snapshot)
        }
        // There before the job, or not known (a job of an older daemon).
        for kept in [true, NSNull(), nil] as [Any?] {
            XCTAssertNotNil(delete(file.path, kept), "not told: \(String(describing: kept))")
        }
        XCTAssertNil(delete(file.path, false, state: "failed"))
        XCTAssertTrue(FileManager.default.fileExists(atPath: file.path))

        XCTAssertNotNil(delete(dir.path, false), "a folder")
        XCTAssertNil(delete(NSNull(), false))
        XCTAssertTrue(FileManager.default.fileExists(atPath: dir.path))

        XCTAssertNil(delete(file.path, false))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    /// Paused or cancelled, a video has a file only if it is a live stream.
    func testAStoppedRecordingOfTheQueueStaysAndTheAppSaysWhy() throws {
        let file = dir.appendingPathComponent("live 1.mp4")
        try Data("live".utf8).write(to: file)
        func delete(_ state: String, _ kind: String = "video", _ path: Any? = nil, kept: Any? = nil) -> String? {
            var snapshot: [String: Any] = ["state": state, "protocol": kind, "path": path ?? file.path]
            snapshot["kept_existing"] = kept
            return DownloadManager.deleteSavedFile(of: snapshot)
        }
        let told = "“live 1.mp4” was not deleted, because it is the recording of a live stream that was stopped. "
            + "You can delete it in Finder."
        for state in ["paused", "cancelled"] {
            for kept in [nil, NSNull(), false] as [Any?] { XCTAssertEqual(delete(state, kept: kept), told) }
            // As before: nothing to say.
            XCTAssertNil(delete(state, kept: true))
            XCTAssertNil(delete(state, "http"))
            XCTAssertNil(delete(state, "video", NSNull()))
            XCTAssertNil(delete(state, "video", dir.path), "a folder")
            XCTAssertNil(delete(state, "video", dir.path + "/gone.mp4"))
        }
        XCTAssertNil(delete("failed"))
        XCTAssertTrue(FileManager.default.fileExists(atPath: file.path))
    }

    func testDeletingAJobKeepsAFileThatWasThereBeforeIt() throws {
        try useRealDaemon()
        connect()
        let saved = dir.appendingPathComponent("dl/fast.bin")
        try Data("mine".utf8).write(to: saved)
        try kget("queue", "add", "--no-clobber", "http://127.0.0.1:\(port)/fast.bin")
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        manager.deleteDownload(row("fast.bin")!, deleteFile: true)
        XCTAssertTrue(waitUntil { self.row("fast.bin") == nil && self.manager.fileNotice != nil })
        XCTAssertEqual(try String(contentsOf: saved, encoding: .utf8), "mine")
    }

    func testQueueJobsOfferOnlyWhatTheDaemonAccepts() {
        func job(_ status: DownloadStatus) -> Download {
            var download = Download(id: UUID(), url: "https://example.com/a", outputPath: "/tmp",
                                    fullFilePath: "/tmp/a", status: status, progress: 0, speed: "", eta: "")
            download.queueJobId = 1
            return download
        }
        XCTAssertTrue(job(.pending).canPause)
        XCTAssertTrue(job(.paused).canResume)
        XCTAssertFalse(job(.paused).canCancel)
        XCTAssertTrue(job(.failed).canRestart)
        XCTAssertFalse(job(.completed).canRestart)
        XCTAssertTrue(job(.completed).isRepeatable)
        XCTAssertFalse(job(.failed).isRepeatable)

        var later = job(.pending)
        XCTAssertNil(later.startsAt)
        later.scheduledAt = Date().addingTimeInterval(3600)
        XCTAssertNotNil(later.startsAt)
    }

    // MARK: - Download again

    private func names() -> [String] { manager.downloads.map(\.filename).sorted() }

    private func files() throws -> [String] {
        try FileManager.default.contentsOfDirectory(atPath: dir.appendingPathComponent("dl").path).sorted()
    }

    func testDownloadAgainReplacesTheFileAndAddsARow() throws {
        try useRealDaemon()
        connect()
        let first = try add("fast.bin", until: .completed)
        let saved = dir.appendingPathComponent("dl/fast.bin")
        XCTAssertEqual(DownloadManager.repeatTitle(first), "Download Again and Replace File")
        XCTAssertFalse(manager.sharesFile(first))
        try Data("mine".utf8).write(to: saved)
        XCTAssertTrue(manager.canRepeat(first))
        // The second click comes before the answer to the first.
        manager.repeatDownload(first)
        manager.repeatDownload(first)
        XCTAssertTrue(waitUntil {
            self.manager.downloads.count == 2 && self.manager.downloads.allSatisfy { $0.status == .completed }
        }, daemonReport())
        XCTAssertEqual(names(), ["fast.bin", "fast.bin"])
        XCTAssertEqual(manager.downloads.last?.queueJobId, first.queueJobId, "the new one is on top")
        XCTAssertEqual(try files(), ["fast.bin"])
        XCTAssertEqual(try Data(contentsOf: saved).count, 1 << 20)
        XCTAssertEqual(try daemonJobs().count, 2)
        XCTAssertNil(manager.queueError)
        XCTAssertTrue(manager.downloads.allSatisfy(manager.sharesFile))

        // Removing one from the list only leaves the file to the other.
        manager.deleteDownload(first)
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        XCTAssertEqual(try files(), ["fast.bin"])
        XCTAssertFalse(manager.sharesFile(manager.downloads[0]))
        XCTAssertTrue(manager.canRepeat(manager.downloads[0]))
    }

    func testDownloadAgainIsNotOfferedWhileTheLinkDownloads() throws {
        try useRealDaemon()
        connect()
        let first = try add("slow.bin", until: .completed)
        manager.repeatDownload(first)
        XCTAssertFalse(manager.canRepeat(first), "before the answer")
        XCTAssertTrue(waitUntil { self.manager.repeatingJobs.isEmpty })
        XCTAssertEqual(manager.downloads.count, 2, "the row comes with the answer")
        XCTAssertFalse(manager.canRepeat(first), "while it runs")
        // The first file stays until the new one is complete.
        XCTAssertEqual(try Data(contentsOf: dir.appendingPathComponent("dl/slow.bin")).count, 1 << 20)
        manager.cancelDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { self.manager.downloads[0].status == .cancelled }, daemonReport())
        XCTAssertEqual(try Data(contentsOf: dir.appendingPathComponent("dl/slow.bin")).count, 1 << 20)
        XCTAssertTrue(manager.canRepeat(first))
    }

    func testDownloadAgainSaysWhyTheFolderIsRefused() throws {
        try useRealDaemon()
        connect()
        _ = try add("fast.bin", until: .completed)
        manager.queue.disconnect()
        try kget("daemon", "stop")
        try write(config: ["daemon": ["download_dir": try newFolder("other").path]])
        manager.defaultDownloadPath = dir.appendingPathComponent("other")
        connect()
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        manager.repeatDownload(try XCTUnwrap(row("fast.bin")))
        XCTAssertTrue(waitUntil { self.manager.queueError != nil })
        let message = try XCTUnwrap(manager.queueError)
        XCTAssertTrue(message.hasPrefix("“fast.bin” was not downloaded again"), message)
        XCTAssertEqual(manager.downloads.count, 1)
        XCTAssertTrue(manager.repeatingJobs.isEmpty)
    }

    func testDownloadAgainOfAJobThatIsGoneRemovesTheRow() throws {
        try useRealDaemon()
        connect()
        let old = try add("fast.bin", until: .completed)
        manager.deleteDownload(old)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        manager.repeatDownload(old)
        XCTAssertTrue(waitUntil { self.manager.repeatingJobs.isEmpty })
        XCTAssertNil(manager.queueError)
        XCTAssertTrue(manager.downloads.isEmpty)
    }

    /// Answers as a daemon with these `methods` and one completed job.
    private func useFakeDaemon(methods: String, handedOff: Bool) throws {
        let script = """
        import json, socket, sys
        s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(5); print("ready", flush=True)
        job = {"id": 1, "state": "completed", "protocol": "torrent", "handed_off": sys.argv[3] == "true",
               "job": {"url": "magnet:?xt=urn:btih:abc", "output": "/tmp"}}
        answers = {"version": {"protocol": 1, "methods": sys.argv[2].split()}, "list": {"jobs": [job]}}
        while True:
            c = s.accept()[0]
            for line in c.makefile():
                r = json.loads(line)
                c.sendall((json.dumps({"id": r["id"], "result": answers.get(r["method"], {})}) + "\\n").encode())
        """
        server?.terminate()
        server?.waitUntilExit()
        let socket = dir.appendingPathComponent("daemon.sock").path
        try? FileManager.default.removeItem(atPath: socket)
        let python = Process(), output = Pipe()
        python.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        python.arguments = ["python3", "-c", Self.endsWithTheTests + script, socket, methods, "\(handedOff)"]
        python.standardOutput = output
        try python.run()
        server = python
        XCTAssertFalse(output.fileHandleForReading.availableData.isEmpty)
    }

    func testDownloadAgainIsOfferedOnlyWhenTheDaemonCanDoIt() throws {
        try useFake(#"{"v":1,"event":"config","key":"x","value":null,"daemon":"reloaded"}"#)
        for (methods, handedOff, expected) in [("list repeat", false, true), ("list resume", false, false),
                                               ("list repeat", true, false)] {
            try useFakeDaemon(methods: methods, handedOff: handedOff)
            connect()
            XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
            XCTAssertEqual(DownloadManager.repeatTitle(manager.downloads[0]), "Download Again", "a torrent")
            XCTAssertEqual(manager.canRepeat(manager.downloads[0]), expected, "\(methods) \(handedOff)")
            manager.queue.disconnect()
            XCTAssertFalse(manager.canRepeat(manager.downloads[0]), "without a queue")
        }
    }

    // MARK: - New downloads

    private func link(_ name: String) -> String { "http://127.0.0.1:\(port)/\(name)" }

    private func start(_ name: String, in folder: URL? = nil) {
        XCTAssertTrue(manager.startDownload(url: link(name), outputPath: (folder ?? dir.appendingPathComponent("dl")).path),
                      manager.lastStartError ?? "")
    }

    /// For a failure: what the daemon has, and its log.
    private func daemonReport() -> String {
        let log = try? String(contentsOf: dir.appendingPathComponent("daemon.log"), encoding: .utf8)
        let config = try? String(contentsOf: dir.appendingPathComponent("config.json"), encoding: .utf8)
        let jobs = (try? daemonJobs()) ?? []
        return "\(jobs.map { "\($0["id"] ?? "") \($0["state"] ?? "") \($0["error"] ?? "") \($0["progress"] ?? "")" })\n\(config ?? "")\n\(log?.suffix(3000) ?? "")"
    }

    private func daemonJobs() throws -> [[String: Any]] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: Data(try kget("queue", "list", "--json").utf8)) as? [[String: Any]])
    }

    /// kget whose `daemon` fails and whose downloads finish; notes its calls.
    private func useFakeWithoutDaemon() throws {
        try useFake("")
        try """
        #!/bin/sh
        echo "$@" >> '\(dir.path)/calls'
        case "$1" in
            daemon) echo "no daemon today" >&2; exit 1;;
            config) echo '{"v":1,"event":"config","key":"x","value":null,"daemon":"not_running"}';;
            *) echo '{"v":1,"event":"started"}';;
        esac
        """.write(to: dir.appendingPathComponent("fake"), atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: dir.appendingPathComponent("fake").path)
    }

    private func downloadCalls() -> [String] {
        ((try? String(contentsOf: dir.appendingPathComponent("calls"), encoding: .utf8)) ?? "")
            .split(separator: "\n").map(String.init).filter { $0.contains("--jsonl") }
    }

    func testTwentyLinksKeepToTheLimitAndStayWhenTheAppOpensAgain() throws {
        try useRealDaemon()
        try write(config: ["daemon": ["download_dir": dir.appendingPathComponent("dl").path, "max_concurrent": 2]])
        connect()
        (1...20).forEach { start("slow\($0).bin") }
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 20 && self.manager.downloads.allSatisfy { $0.queueJobId != nil } })
        XCTAssertTrue(waitUntil { self.manager.runningCount == 2 })
        for _ in 0..<5 {
            XCTAssertLessThanOrEqual(try daemonJobs().filter { $0["state"] as? String == "running" }.count, 2)
            RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        }
        XCTAssertTrue(waitUntil { self.manager.downloads.contains { $0.progress > 20 } }, daemonReport())

        // The app closes and opens again.
        manager.queue.disconnect()
        let before = Set(manager.downloads.compactMap(\.queueJobId))
        manager = DownloadManager()
        manager.showNotifications = false
        manager.kgetBinaryPath = { [binary] in binary }
        connect()
        XCTAssertTrue(waitUntil { Set(self.manager.downloads.compactMap(\.queueJobId)) == before })
        XCTAssertTrue(manager.downloads.contains { $0.progress > 20 })
    }

    func testADaemonCrashLosesNoDownload() throws {
        try useRealDaemon()
        connect()
        start("slow.bin")
        XCTAssertTrue(waitUntil { (self.row("slow.bin")?.progress ?? 0) > 5 })
        let id = row("slow.bin")?.id
        kill(try XCTUnwrap(daemonPid()), SIGKILL)
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        connect()
        XCTAssertTrue(waitUntil(20) { self.row("slow.bin")?.status == .completed }, "\(String(describing: row("slow.bin")))")
        XCTAssertEqual(manager.downloads.map(\.id), [id])
        XCTAssertEqual(try Data(contentsOf: dir.appendingPathComponent("dl/slow.bin")),
                       Data((0..<4096).flatMap { _ in UInt8.min...UInt8.max }))
    }

    /// The app cannot know whether a frozen daemon got the download: it must
    /// be neither lost nor downloaded twice.
    func testADownloadSentToAFrozenDaemonIsThereOnce() throws {
        try useRealDaemon()
        connect()
        let pid = try XCTUnwrap(daemonPid())
        manager.queue.replyTimeout = 0.5
        kill(pid, SIGSTOP)
        start("slow.bin")
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
        XCTAssertEqual(row("slow.bin")?.status, .pending)
        manager.queue.replyTimeout = 10
        kill(pid, SIGCONT)
        XCTAssertTrue(waitUntil(20) { self.row("slow.bin")?.status == .completed }, "\(manager.downloads)")
        XCTAssertEqual(manager.downloads.count, 1)
        XCTAssertEqual(try daemonJobs().count, 1)
        XCTAssertTrue(manager.unconfirmed.isEmpty)
    }

    func testADownloadLostWithTheDaemonIsSentAgain() throws {
        try useRealDaemon()
        connect()
        let pid = try XCTUnwrap(daemonPid())
        kill(pid, SIGSTOP) // sent, never read
        start("fast.bin")
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        kill(pid, SIGKILL)
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        XCTAssertEqual(row("fast.bin")?.status, .pending)
        connect()
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed }, "\(manager.downloads)")
        XCTAssertEqual(try daemonJobs().count, 1)
    }

    func testWithoutADaemonDownloadsRunInTheApp() throws {
        try useFakeWithoutDaemon()
        manager.startQueue()
        manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path)
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .completed })
        guard case .unavailable(let reason) = manager.queueState else { return XCTFail("\(manager.queueState)") }
        XCTAssertTrue(reason.contains("no daemon today"), reason)
        XCTAssertEqual(downloadCalls().count, 1)
    }

    func testADownloadCancelledBeforeTheQueueStartsNeverRuns() throws {
        try useFakeWithoutDaemon()
        manager.startQueue()
        manager.startDownload(url: "https://example.com/a.bin", outputPath: dir.path)
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        manager.cancelDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertEqual(manager.downloads.first?.status, .cancelled)
        XCTAssertEqual(downloadCalls(), [])
    }

    func testAFolderTheQueueRefusesRunsInTheApp() throws {
        try useRealDaemon()
        connect()
        let folder = try newFolder("other")
        start("fast.bin", in: folder)
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed }, "\(String(describing: row("fast.bin")))")
        XCTAssertNil(row("fast.bin")?.queueJobId)
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("fast.bin").path))
        XCTAssertTrue(manager.queueError?.contains("saves only in") == true)
        XCTAssertEqual(try daemonJobs().count, 0)
    }

    func testATorrentRunsInTheAppWhenTheDaemonCannotDownloadIt() throws {
        try useRealDaemon()
        connect()
        // Never the real binary: without torrent support it would open the
        // magnet link in the Mac's torrent app.
        try useFakeWithoutDaemon()
        try XCTSkipIf(manager.queue.hasTorrent, "this kget has torrent support")
        manager.startDownload(url: "magnet:?xt=urn:btih:\(String(repeating: "a", count: 40))", outputPath: dir.path)
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .completed })
        XCTAssertTrue(manager.queueLacksTorrent)
        XCTAssertEqual(downloadCalls().count, 1)
    }

    /// With a kget built with `torrent-native` (as in the app).
    func testATorrentGoesToADaemonThatCanDownloadIt() throws {
        try useRealDaemon()
        connect()
        try XCTSkipUnless(manager.queue.hasTorrent, "this kget has no torrent support")
        try useFakeWithoutDaemon()
        manager.startDownload(url: "magnet:?xt=urn:btih:\(String(repeating: "a", count: 40))&dn=film",
                              outputPath: dir.appendingPathComponent("dl").path)
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.queueJobId != nil })
        XCTAssertEqual(manager.downloads.first?.isTorrent, true)
        XCTAssertEqual(manager.downloads.first?.filename, "film")
        XCTAssertFalse(manager.queueLacksTorrent)
        XCTAssertEqual(downloadCalls(), [])
        manager.deleteDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
    }

    func testALinkWithAPasswordStaysOneRowWithoutIt() throws {
        try useRealDaemon()
        connect()
        XCTAssertTrue(manager.startDownload(url: "http://user:secret@127.0.0.1:\(port)/fast.bin", outputPath: dir.appendingPathComponent("dl").path))
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        XCTAssertEqual(manager.downloads.map(\.url), [link("fast.bin")])
    }

    func testALinkWithAPasswordIsNotDownloadedTwiceAtOnce() throws {
        try useRealDaemon()
        connect()
        let link = "http://user:secret@127.0.0.1:\(port)/slow1.bin", folder = dir.appendingPathComponent("dl").path
        XCTAssertTrue(manager.startDownload(url: link, outputPath: folder))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.queueJobId != nil })
        XCTAssertFalse(manager.startDownload(url: link, outputPath: folder))
        XCTAssertEqual(manager.lastStartError, "This download is already in the list.")
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        XCTAssertEqual(manager.downloads.count, 1)
        XCTAssertEqual(try daemonJobs().count, 1)
    }

    func testAnExistingFileIsKeptAndTheRowShowsTheNewName() throws {
        try useRealDaemon()
        connect()
        let old = dir.appendingPathComponent("dl/fast.bin")
        try Data("mine".utf8).write(to: old)
        start("fast.bin")
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        XCTAssertEqual(row("fast.bin")?.filename, "fast (1).bin")
        XCTAssertEqual(try String(contentsOf: old, encoding: .utf8), "mine")
    }

    func testAnISOFromTheQueueIsHashed() throws {
        try useRealDaemon()
        connect()
        manager.verifyISOIntegrity = true
        start("fast.iso")
        XCTAssertTrue(waitUntil { self.row("fast.iso")?.sha256Checksum != nil }, "\(String(describing: row("fast.iso")))")
        XCTAssertTrue(waitUntil { self.row("fast.iso")?.status == .completed })
    }

    func testAWrongChecksumFailsInTheQueue() throws {
        try useRealDaemon()
        connect()
        manager.startDownload(url: link("fast.bin"), outputPath: dir.appendingPathComponent("dl").path,
                              expectedSHA256: String(repeating: "0", count: 64))
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .failed })
        XCTAssertNotNil(row("fast.bin")?.queueJobId)
    }

    func testTheOptionsOfADownloadReachTheDaemon() {
        func params(_ url: String, advanced: Bool = false, sha: String? = nil) -> NSDictionary {
            manager.submitParams(for: Download(
                id: UUID(), url: url, outputPath: "/d", fullFilePath: "/d/" + (url as NSString).lastPathComponent,
                status: .pending, progress: 0, speed: "", eta: "", expectedSHA256: sha, isAdvanced: advanced)) as NSDictionary
        }
        manager.videoQuality = "720p"
        manager.autoExtract = true
        XCTAssertEqual(params("https://h/a.zip", advanced: true, sha: "ab"),
                       ["url": "https://h/a.zip", "dir": "/d", "advanced": true, "sha256": "ab", "extract": true])
        XCTAssertEqual(params("https://youtu.be/x", advanced: true),
                       ["url": "https://youtu.be/x", "dir": "/d", "protocol": "video", "quality": "720p"])
        XCTAssertEqual(params("webdav://h/a.bin", advanced: true), ["url": "webdav://h/a.bin", "dir": "/d"])
    }

    func testQuittingWaitsForDownloadsTheQueueDidNotTakeYet() throws {
        XCTAssertEqual(manager.queueAtQuit {}, .terminateNow)
        try useRealDaemon()
        manager.startQueue()
        start("slow.bin")
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        var quit = false
        XCTAssertEqual(manager.queueAtQuit(limit: 30) { quit = true }, .terminateLater)
        XCTAssertTrue(waitUntil(30) { quit })
        XCTAssertEqual(try daemonJobs().count, 1)
    }

    func testQuittingDoesNotWaitForever() throws {
        try useRealDaemon()
        connect()
        kill(try XCTUnwrap(daemonPid()), SIGSTOP)
        start("slow.bin")
        XCTAssertTrue(waitUntil { !self.manager.unconfirmed.isEmpty })
        var quit = false
        XCTAssertEqual(manager.queueAtQuit(limit: 0.3) { quit = true }, .terminateLater)
        XCTAssertTrue(waitUntil(5) { quit })
    }

    // MARK: - The question when quitting

    func testQuittingAsksOnlyWhenSomethingDownloads() throws {
        try useRealDaemon()
        connect()
        let person = FakePerson(.cancel)
        XCTAssertTrue(manager.quit(asking: person), "an empty list")
        _ = try add("fast.bin", until: .completed)
        let time = DateFormatter()
        time.locale = Locale(identifier: "en_US_POSIX")
        time.dateFormat = "yyyy-MM-dd HH:mm"
        try kget("queue", "add", link("slow1.bin"), "--at", time.string(from: Date().addingTimeInterval(7200)))
        XCTAssertTrue(waitUntil { self.row("slow1.bin")?.startsAt != nil })
        let held = try add("slow2.bin")
        manager.pauseDownload(held)
        XCTAssertTrue(waitUntil { self.row("slow2.bin")?.status == .paused })
        XCTAssertTrue(manager.quit(asking: person), "completed, scheduled and paused")
        XCTAssertEqual(person.asked, [])

        _ = try add("slow3.bin")
        XCTAssertFalse(manager.quit(asking: person))
        XCTAssertEqual(person.asked, ["1 0"])
        XCTAssertEqual(row("slow3.bin")?.status, .downloading)
    }

    func testQuittingCanLeaveTheQueueRunningOrPauseIt() throws {
        var settings = try config()
        settings["daemon"] = ["download_dir": dir.appendingPathComponent("dl").path, "max_concurrent": 2]
        try write(config: settings)
        try useRealDaemon()
        connect()
        for i in 1...4 { start("slow\(i).bin") }
        XCTAssertTrue(waitUntil { self.manager.runningCount == 2 && self.manager.unconfirmed.isEmpty })
        XCTAssertTrue(manager.quit(asking: FakePerson(.goOn)))
        XCTAssertEqual(try daemonJobs().filter { $0["state"] as? String == "running" }.count, 2)

        let person = FakePerson(.pause)
        XCTAssertTrue(manager.quit(asking: person))
        XCTAssertEqual(person.asked, ["4 0"])
        XCTAssertEqual(try daemonJobs().compactMap { $0["state"] as? String }, Array(repeating: "paused", count: 4))
        // Those that waited did not start in the place of the others.
        XCTAssertEqual(try files().filter { $0.contains("slow3") || $0.contains("slow4") }, [])
    }

    func testQuittingShowsTheLinksStillToSend() throws {
        try useRealDaemon()
        connect()
        let links = (1...300).map { link("slow\($0).bin") }
        XCTAssertTrue(manager.startDownloads(links, outputPath: dir.appendingPathComponent("dl").path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.unconfirmed.count > 200 })
        let changesMind = FakePerson(.goOn, waits: false)
        XCTAssertFalse(manager.quit(asking: changesMind))
        XCTAssertEqual(changesMind.asked, ["300 0"])
        XCTAssertTrue(try XCTUnwrap(changesMind.texts.first).contains(" left. If you quit now, KGet does not download them."))

        XCTAssertTrue(manager.quit(asking: FakePerson(.goOn)))
        XCTAssertEqual(manager.unconfirmed.count, 0)
        XCTAssertEqual(try daemonJobs().count, 300)
    }

    /// The daemon stops answering: the person decides, not a time limit.
    func testAPauseWithoutAnAnswerDoesNotQuitByItself() throws {
        try useRealDaemon()
        connect()
        _ = try add("slow.bin")
        kill(try XCTUnwrap(daemonPid()), SIGSTOP)
        let person = FakePerson(.pause, waits: true, limit: 0.5)
        XCTAssertFalse(manager.quit(asking: person))
        XCTAssertEqual(person.texts, ["1 left. If you quit now, it goes on in the background."])
    }

    func testAQueueThatStopsWhilePausingDoesNotCountAsPaused() throws {
        try useRealDaemon()
        connect()
        _ = try add("slow.bin")
        let pid = try XCTUnwrap(daemonPid())
        manager.kgetBinaryPath = { nil } // it does not start again
        kill(pid, SIGSTOP)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { kill(pid, SIGKILL) }
        let person = FakePerson(.pause, limit: 2)
        XCTAssertFalse(manager.quit(asking: person))
        XCTAssertEqual(person.lastText, "The download queue stopped with 1 left. If you quit now, it goes on when it starts again.")
    }

    func testTheQuestionSaysWhatHappensToEachDownload() {
        XCTAssertEqual(QuitAlerts.title(1), "Quit while a download is in progress?")
        XCTAssertEqual(QuitAlerts.title(3), "Quit while 3 downloads are in progress?")
        XCTAssertFalse(QuitAlerts.text(queued: 2, own: 0, signIn: 0).contains("in the app"))
        XCTAssertTrue(QuitAlerts.text(queued: 2, own: 1, signIn: 0).contains("One of them runs in the app and stops"))
        XCTAssertFalse(QuitAlerts.text(queued: 0, own: 2, signIn: 0).contains("queue"))
        XCTAssertFalse(QuitAlerts.text(queued: 0, own: 2, signIn: 0).contains("sign-in"))
        XCTAssertTrue(QuitAlerts.text(queued: 0, own: 1, signIn: 1).contains("one download needs its link added again"))
    }

    /// The person deletes the row while the daemon does not answer.
    func testADownloadDeletedWithoutAnAnswerLeavesTheDaemonToo() throws {
        try useRealDaemon()
        connect()
        let old = dir.appendingPathComponent("dl/slow.bin")
        try Data("mine".utf8).write(to: old)
        let pid = try XCTUnwrap(daemonPid())
        manager.queue.replyTimeout = 0.5
        kill(pid, SIGSTOP)
        start("slow.bin")
        XCTAssertTrue(waitUntil { self.manager.unconfirmed.values.first?.step == .unknown })
        manager.deleteDownload(manager.downloads[0], deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        manager.queue.replyTimeout = 10
        kill(pid, SIGCONT)
        XCTAssertTrue(waitUntil { self.manager.unconfirmed.isEmpty })
        XCTAssertTrue(waitUntil { (try? self.daemonJobs().isEmpty) == true })
        XCTAssertTrue(manager.downloads.isEmpty)
        XCTAssertEqual(try String(contentsOf: old, encoding: .utf8), "mine")
    }

    /// Not sent yet, and refused: neither has a file of its own.
    func testDeletingADownloadThatSavedNothingKeepsTheFileOfThatName() throws {
        try useRealDaemon()
        let old = dir.appendingPathComponent("dl/slow.bin")
        try Data("mine".utf8).write(to: old)
        manager.startQueue()
        start("slow.bin")
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        XCTAssertEqual(manager.unconfirmed.values.first?.step, .waiting)
        manager.deleteDownload(manager.downloads[0], deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertEqual(try String(contentsOf: old, encoding: .utf8), "mine")

        XCTAssertTrue(waitUntil(30) { self.manager.queueState == .connected })
        manager.startDownload(url: link("slow.bin"), outputPath: dir.appendingPathComponent("dl").path, expectedSHA256: "bad")
        XCTAssertTrue(waitUntil { self.row("slow.bin")?.status == .failed })
        XCTAssertNil(row("slow.bin")?.queueJobId)
        manager.deleteDownload(try XCTUnwrap(row("slow.bin")), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertEqual(try String(contentsOf: old, encoding: .utf8), "mine")
        XCTAssertEqual(try daemonJobs().count, 0)
    }

    func testDeletingADownloadOfTheAppDeletesOnlyWhatItSaved() throws {
        try useRealDaemon() // never started: the app runs the downloads
        let folder = dir.appendingPathComponent("dl")
        start("fast.bin")
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        XCTAssertNil(row("fast.bin")?.queueJobId)
        manager.deleteDownload(try XCTUnwrap(row("fast.bin")), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.appendingPathComponent("fast.bin").path))
        XCTAssertNil(manager.queueError)

        let old = folder.appendingPathComponent("missing.bin")
        try Data("mine".utf8).write(to: old)
        start("missing.bin")
        XCTAssertTrue(waitUntil { self.row("missing.bin")?.status == .failed })
        manager.deleteDownload(try XCTUnwrap(row("missing.bin")), deleteFile: true)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertEqual(try String(contentsOf: old, encoding: .utf8), "mine")
    }

    /// The Delete alert keeps a copy of the row.
    func testDeletingWithAnOldCopyOfTheRowRemovesTheJob() throws {
        try useRealDaemon()
        manager.startQueue()
        start("slow.bin")
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 1 })
        let copy = manager.downloads[0]
        XCTAssertNil(copy.queueJobId)
        XCTAssertTrue(waitUntil(30) { self.manager.downloads[0].queueJobId != nil })
        manager.deleteDownload(copy)
        XCTAssertTrue(waitUntil { self.manager.downloads.isEmpty })
        XCTAssertTrue(waitUntil { (try? self.daemonJobs().isEmpty) == true })
    }

    /// Another program adds the same link, without the checksum.
    func testAJobWithoutTheChecksumIsNotTakenForTheLostOne() throws {
        try useRealDaemon()
        connect()
        let pid = try XCTUnwrap(daemonPid())
        kill(pid, SIGSTOP)
        manager.startDownload(url: link("fast.bin"), outputPath: dir.appendingPathComponent("dl").path,
                              expectedSHA256: String(repeating: "0", count: 64))
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        kill(pid, SIGKILL)
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        try kget("daemon")
        try kget("queue", "add", link("fast.bin"))
        connect()
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 2 && !self.manager.downloads.contains { [.pending, .downloading, .verifying].contains($0.status) } })
        XCTAssertEqual(Set(manager.downloads.map(\.status)), [.completed, .failed])
        XCTAssertEqual(manager.downloads.first { $0.expectedSHA256 != nil }?.status, .failed)
    }

    /// The right side is what the daemon gives.
    func testALinkIsKnownWithoutItsPassword() {
        for (sent, job) in [
            ("http://u:p@host.com", "http://host.com/"), ("http://u:p@host.com:80/a", "http://host.com/a"),
            ("https://u:p@HOST.com/a b.bin", "https://host.com/a%20b.bin"), ("ftp://u@h/x", "ftp://h/x"),
            ("http://u:p@h/\u{E1}.bin", "http://h/%C3%A1.bin"), ("http://u:p@h/f[1].bin?a=b", "http://h/f[1].bin?a=b"),
            ("http://u:p@h?q=1", "http://h/?q=1"),
        ] { XCTAssertTrue(DownloadManager.sameLink(sent, job), sent) }
        XCTAssertFalse(DownloadManager.sameLink("http://u:p@h/a", "http://h/b"))
        XCTAssertFalse(DownloadManager.sameLink("http://u:p@h:81/a", "http://h/a"))
    }

    func testALinkIsShownWithoutItsPassword() {
        for (link, shown) in [
            ("https://u:p@h.com/a.zip", "https://h.com/a.zip"), ("ftp://u@h/x", "ftp://h/x"),
            ("sftp://u:p%40q@h:22/x", "sftp://h:22/x"), ("https://u:a@b@h/x", "https://h/x"),
            ("https://u:a/b@h/x", "https://h/x"), ("https://u:a#b@h/x", "https://h/x"), ("https://u:?a@h/x", "https://h/x"),
            // Nothing to hide.
            ("https://h.com/@me/a?m=a@b", "https://h.com/@me/a?m=a@b"), ("https://h:8080/@me", "https://h:8080/@me"),
            ("http://[::1]:80/a@b", "http://[::1]:80/a@b"), ("/tmp/a@b.torrent", "/tmp/a@b.torrent"),
            ("magnet:?xt=urn:btih:abc&dn=a@b", "magnet:?xt=urn:btih:abc&dn=a@b"),
        ] { XCTAssertEqual(UrlPattern.shown(link), shown) }
    }

    func testCopyURLLeavesThePasswordOutAndIsNotOfferedBack() {
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        manager.pasteboard = board
        let link = "https://user:secret@example.com/a.zip"
        let row = manager.createDownload(url: link, outputPath: dir.path, advanced: false)
        manager.downloads = [row]
        manager.copyURL(row)
        XCTAssertEqual(board.string(forType: .string), "https://example.com/a.zip")
        // The row keeps what a retry in the app needs.
        XCTAssertEqual(manager.downloads.first?.url, link)

        manager.checkClipboard()
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        XCTAssertNil(manager.clipboardDetectedURL)
        board.clearContents()
        board.setString("https://user:secret@example.com/b.zip", forType: .string)
        manager.checkClipboard()
        XCTAssertTrue(waitUntil { self.manager.clipboardDetectedURL == "https://user:secret@example.com/b.zip" })
    }

    // MARK: - Links with a pattern

    private func expand(_ link: String) throws -> UrlPattern {
        let done = expectation(description: "expand"), manager = manager!
        var answer = UrlPattern.checking
        Task { @MainActor in
            answer = await manager.expand(link)
            done.fulfill()
        }
        wait(for: [done], timeout: 30)
        return answer
    }

    func testTheFilesOfAPatternGoThroughTheQueueInOrder() throws {
        try useRealDaemon()
        guard case .links(let links) = try expand(link("fast[01-60].bin")) else { return XCTFail("no list") }
        XCTAssertEqual(links.first, link("fast01.bin"))
        XCTAssertEqual(links.count, 60)
        manager.startQueue()
        // Also while the queue is still starting.
        XCTAssertTrue(manager.startDownloads(links, outputPath: dir.appendingPathComponent("dl").path, advanced: false))
        XCTAssertTrue(waitUntil(60) { self.manager.downloads.count == 60 && self.manager.downloads.allSatisfy { $0.status == .completed } })
        let rows = manager.downloads.sorted { $0.queueJobId ?? 0 < $1.queueJobId ?? 0 }
        XCTAssertEqual(rows.map(\.url), links)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: dir.appendingPathComponent("dl").path).count, 60)
    }

    /// Another program adds a download while answers are on their way.
    func testAJobOfAnotherProgramShowsAmongManyFiles() throws {
        try useRealDaemon()
        connect()
        guard case .links(let links) = try expand(link("fast[1-100].bin")) else { return XCTFail("no list") }
        XCTAssertTrue(manager.startDownloads(links, outputPath: dir.appendingPathComponent("dl").path, advanced: false))
        try kget("queue", "add", link("fast-other.bin"))
        XCTAssertTrue(waitUntil(60) { self.manager.downloads.count == 101 && self.manager.downloads.allSatisfy { $0.status == .completed } })
        XCTAssertNotNil(row("fast-other.bin"))
    }

    func testManyFilesNeverRunInTheApp() throws {
        try useFakeWithoutDaemon()
        let links = (1...20).map { "https://example.com/\($0)" }
        // The queue stops working after the click.
        manager.startQueue()
        XCTAssertTrue(manager.startDownloads(links, outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 20 && self.manager.downloads.allSatisfy { $0.status == .failed } })
        XCTAssertNotNil(manager.downloads[0].error)
        XCTAssertEqual(downloadCalls(), [])
        // And with it known to be stopped, nothing is added.
        XCTAssertFalse(manager.startDownloads(["https://example.com/x", "https://example.com/y"], outputPath: dir.path, advanced: false))
        XCTAssertEqual(manager.downloads.count, 20)
    }

    func testManyFilesNeedAFolderOfTheQueue() throws {
        try useRealDaemon()
        connect()
        XCTAssertFalse(manager.startDownloads([link("fast1"), link("fast2")], outputPath: try newFolder("other").path, advanced: false))
        XCTAssertTrue(manager.lastStartError?.contains("saves only in") == true)
    }

    func testAPatternKeepsTheLoginAwayFromTheProcess() throws {
        try useFake(#"{"v":1,"event":"url_list","count":2,"urls":["https://h/1?t=a@b","https://h/2"],"outputs":[null,null]}"#)
        XCTAssertEqual(try expand("https://user:secret@h/[1-2]"),
                       .links(["https://user:secret@h/1?t=a@b", "https://user:secret@h/2"]))
        XCTAssertEqual(try String(contentsOf: dir.appendingPathComponent("calls"), encoding: .utf8),
                       "--expand-url --jsonl -- https://h/[1-2]\n")
        XCTAssertEqual(UrlPattern.shown("https://user:secret@h/1"), "https://h/1")
    }

    func testAPatternThatIsTooBigShowsTheEnginesError() throws {
        try useRealDaemon()
        guard case .invalid(let message) = try expand(link("[1-99999]")) else { return XCTFail("no error") }
        XCTAssertTrue(message.contains("10000"), message)
    }

    /// The limit is for a queue that stopped answering, not for a long list.
    func testQuittingSendsTheWholePattern() throws {
        try useRealDaemon()
        connect()
        let links = (1...1000).map { link("slow\($0).bin") }
        XCTAssertTrue(manager.startDownloads(links, outputPath: dir.appendingPathComponent("dl").path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.unconfirmed.count > 900 })
        var quit = false
        XCTAssertEqual(manager.queueAtQuit(limit: 0.4) { quit = true }, .terminateLater)
        XCTAssertTrue(waitUntil(60) { quit })
        XCTAssertEqual(manager.unconfirmed.count, 0)
        XCTAssertEqual(try daemonJobs().count, 1000)
    }

    /// One change of the list for all of them, or the window freezes.
    func testAQueueThatStopsFailsThePatternAtOnce() throws {
        try useFakeWithoutDaemon()
        manager.queueState = .connecting
        XCTAssertTrue(manager.startDownloads((1...4000).map { "https://example.com/\($0)" }, outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 4000 })
        manager.queueState = .unavailable("stopped")
        var changes = 0
        let watch = manager.$downloads.dropFirst().sink { _ in changes += 1 }
        manager.sendWaiting()
        watch.cancel()
        XCTAssertEqual(changes, 1)
        XCTAssertTrue(manager.downloads.allSatisfy { $0.status == .failed && $0.error != nil })
        XCTAssertTrue(manager.unconfirmed.isEmpty)
    }

    func testAFolderRefusedLaterDoesNotSayTheAppDownloads() throws {
        try useRealDaemon()
        manager.startQueue() // the folder is not known yet
        XCTAssertTrue(manager.startDownloads([link("fast1"), link("fast2")], outputPath: try newFolder("other").path, advanced: false))
        XCTAssertTrue(waitUntil(30) { self.manager.downloads.count == 2 && self.manager.downloads.allSatisfy { $0.status == .failed } })
        let error = try XCTUnwrap(manager.downloads[0].error)
        XCTAssertTrue(error.contains("saves only in"), error)
        XCTAssertFalse(error.contains("in the app"), error)
        XCTAssertNil(manager.queueError)
    }

    func testAPasswordThatBreaksTheLinkStaysOutOfTheProcessAndTheScreen() throws {
        try useFake(#"{"v":1,"event":"url_list","count":1,"urls":["x"],"outputs":[null]}"#)
        for link in ["https://user:p/w@h/[1-2]", "https://user:p#w@h/[1-2]", "https://user:p?w@h/[1-2]", "https://user:/w@h/[1-2]"] {
            guard case .invalid(let message) = try expand(link) else { return XCTFail(link) }
            XCTAssertFalse(message.contains("w@"), message)
            XCTAssertEqual(UrlPattern.shown(link), "https://h/[1-2]")
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: dir.appendingPathComponent("calls").path))
        // Not a password: an "@" in the path, with a port, a pattern in it, or IPv6.
        for link in ["https://h/@me/[1-2]", "https://h:80/@me/[1-2]", "https://h:80[1-2]/@me", "https://h:{80,81}/@me",
                     "http://[::1]:80/a@b[1-2]", "http://[fe80::a]/a@b[1-2]", "https://s[1-9:2].h/a@b"] {
            XCTAssertEqual(UrlPattern.shown(link), link)
        }
    }

    func testAPatternOfOneFileGivesItsLink() throws {
        try useRealDaemon()
        XCTAssertEqual(try expand("http://u:p@127.0.0.1:\(port)/f[1-1].bin"), .one("http://u:p@127.0.0.1:\(port)/f1.bin"))
        XCTAssertEqual(try expand(link(#"f\[1-2\].bin"#)), .one(link("f[1-2].bin")))
        // Looks like one, but kget gives it back as it is.
        XCTAssertEqual(try expand(link("f[x-].bin")), .none)
    }

    func testOrdinaryLinksAreNotTakenForPatterns() {
        for link in ["https://h/f[01-10].zip", "https://h/{a,b}.zip", "https://h/f[a-c].zip", "https://h/[0-10:5]"] {
            XCTAssertTrue(UrlPattern.isLikely(link), link)
        }
        for link in ["https://h/a.zip", "http://[::1]/a", "https://h/a?x[]=1", "https://h/f[1].zip",
                     "https://h/{id}", "magnet:?xt=urn:btih:a&dn=[1-2]"] {
            XCTAssertFalse(UrlPattern.isLikely(link), link)
        }
    }

    func testALinkWithAPatternGoesToTheSheet() {
        XCTAssertTrue(manager.startOrList("https://h/f[1-3].zip"))
        XCTAssertEqual(manager.incomingLink, "https://h/f[1-3].zip")
        XCTAssertTrue(manager.showNewDownloadSheet)
        RunLoop.main.run(until: Date().addingTimeInterval(0.05))
        XCTAssertTrue(manager.downloads.isEmpty)
    }

    // MARK: - Shared settings

    func testTheThreeSettingsHoldInADownloadOfTheDaemon() throws {
        try useRealDaemon()
        // A yt-dlp that writes a file: `--version` and the download itself.
        let tool = dir.appendingPathComponent("my yt-dlp")
        try "#!/bin/sh\necho used >> '\(dir.path)/ytdlp-used'\necho 2026.01.01\n".write(to: tool, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        try write(config: ["daemon": ["download_dir": dir.appendingPathComponent("dl").path, "note": 1],
                           "unknown_to_this_version": ["a": 1]])
        connect()

        let folder = try newFolder("other")
        manager.speedLimitKBPerSecond = "200"
        manager.sharedSettingChanged(.limit)
        manager.ytdlpPath = tool.path
        manager.sharedSettingChanged(.ytdlp)
        manager.defaultDownloadPath = folder
        manager.sharedSettingChanged(.folder)
        for setting in [SharedSetting.folder, .ytdlp, .limit] { XCTAssertTrue(isSaved(setting), setting.rawValue) }
        XCTAssertNil(manager.settingNotices[.limit])
        XCTAssertNil(manager.settingNotices[.ytdlp])

        // The rest of the file is still there.
        let saved = try config()
        XCTAssertEqual((saved["unknown_to_this_version"] as? [String: Int]), ["a": 1])
        XCTAssertEqual((saved["daemon"] as? [String: Any])?["note"] as? Int, 1)
        XCTAssertEqual((saved["bandwidth"] as? [String: Any])?["limit"] as? Int, 200 * 1024)

        XCTAssertEqual(manager.folderNotice?.canRestart, true)
        manager.restartQueue(useFolder: true)
        XCTAssertTrue(waitUntil(30) { !self.manager.restartingQueue && self.manager.queueState == .connected })
        XCTAssertNil(manager.folderNotice)

        // This daemon was started while a path was set. If the app gave it in
        // KGET_YTDLP_PATH, that one would win over every later change.
        let second = dir.appendingPathComponent("second")
        try FileManager.default.moveItem(at: tool, to: second)
        manager.ytdlpPath = second.path
        manager.sharedSettingChanged(.ytdlp)
        XCTAssertTrue(isSaved(.ytdlp))
        XCTAssertNil(manager.settingNotices[.ytdlp])

        // 1 MB at 200 KB/s: about 5 s, at once without the limit.
        let start = Date()
        _ = try add("fast.bin", until: .completed)
        XCTAssertGreaterThan(Date().timeIntervalSince(start), 2.5)
        XCTAssertTrue(FileManager.default.fileExists(atPath: folder.appendingPathComponent("fast.bin").path))

        try kget("queue", "add", "--ytdlp", "http://127.0.0.1:\(port)/video")
        XCTAssertTrue(waitUntil { FileManager.default.fileExists(atPath: self.dir.appendingPathComponent("ytdlp-used").path) })
    }

    func testARestartForANewFolderKeepsTheRunningDownload() throws {
        try useRealDaemon()
        connect()
        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        XCTAssertTrue(waitUntil { self.row("slow.bin")!.progress > 5 })
        manager.defaultDownloadPath = try newFolder("other")
        manager.sharedSettingChanged(.folder)
        manager.restartQueue(useFolder: true) // also before the change was written
        XCTAssertTrue(waitUntil(30) { !self.manager.restartingQueue && self.manager.queueState == .connected })
        XCTAssertNil(manager.folderNotice)
        XCTAssertTrue(waitUntil(20) { self.row("slow.bin")?.status == .completed }, "\(String(describing: row("slow.bin")))")
        XCTAssertEqual(row("slow.bin")?.queueJobId, job)
        XCTAssertEqual(try Data(contentsOf: dir.appendingPathComponent("dl/slow.bin")).count, 1 << 20)
    }

    func testARestartForAnotherSettingKeepsTheFolderInTheFile() throws {
        try useRealDaemon()
        manager.defaultDownloadPath = try newFolder("mine")
        connect()
        let before = manager.queue.process
        manager.settingNotices[.ytdlp] = SettingNotice(message: "", canRestart: true)
        manager.restartQueue(useFolder: false)
        XCTAssertTrue(waitUntil(30) { !self.manager.restartingQueue && self.manager.queueState == .connected })
        XCTAssertNotEqual(manager.queue.process, before)
        XCTAssertNil(manager.settingNotices[.ytdlp])
        XCTAssertEqual((try config()["daemon"] as? [String: Any])?["download_dir"] as? String,
                       dir.appendingPathComponent("dl").path)
        XCTAssertNotNil(manager.folderNotice)
    }

    private func restarted(from old: String?) -> Bool {
        waitUntil(30) {
            !self.manager.restartingQueue && self.manager.queueDaemon != nil && self.manager.queueDaemon?.process != old
        }
    }

    func testTheAppRestartsTheQueueItStartedWithoutAsking() throws {
        try useRealDaemon()
        XCTAssertEqual(manager.queueStatus, "Stopped")
        connect()
        XCTAssertEqual(manager.queueStatus, "Running")
        XCTAssertTrue(manager.startedQueueDaemon)
        let daemon = try XCTUnwrap(manager.queueDaemon)
        XCTAssertEqual(daemon.version, try kget("--version").split(separator: " ").last.map { $0.trimmingCharacters(in: .newlines) })
        manager.appVersion = daemon.version
        XCTAssertFalse(manager.queueIsOld)
        XCTAssertEqual(manager.queueDetails, "Version \(daemon.version)")

        let job = try XCTUnwrap(try add("slow.bin").queueJobId)
        manager.confirmQueueRestart = { XCTFail("asked"); return false }
        manager.askToRestartQueue()
        XCTAssertEqual(manager.queueStatus, "Restarting…")
        XCTAssertTrue(restarted(from: daemon.process))
        XCTAssertTrue(manager.startedQueueDaemon)
        XCTAssertNil(manager.queueError)
        XCTAssertTrue(waitUntil(20) { self.row("slow.bin")?.status == .completed })
        XCTAssertEqual(row("slow.bin")?.queueJobId, job)
    }

    func testAQueueOfAnotherProgramRestartsOnlyAfterAsking() throws {
        try useRealDaemon()
        try kget("daemon")
        manager.appVersion = "99.0.0" // old and idle, but not the app's
        connect()
        let first = try XCTUnwrap(manager.queueDaemon)
        XCTAssertFalse(manager.startedQueueDaemon)
        XCTAssertTrue(manager.queueIsOld)
        XCTAssertEqual(manager.queueDetails, "Version \(first.version) (KGet is 99.0.0), started by another program")
        XCTAssertFalse(manager.restartingQueue)

        var asked = 0
        manager.confirmQueueRestart = { asked += 1; return false }
        manager.askToRestartQueue()
        XCTAssertFalse(manager.restartingQueue)
        manager.confirmQueueRestart = { asked += 1; return true }
        manager.askToRestartQueue()
        XCTAssertTrue(restarted(from: first.process))
        XCTAssertEqual(asked, 2)
        XCTAssertTrue(manager.startedQueueDaemon)
    }

    func testAnOldQueueRestartsByItselfOnceWhenNothingDownloads() throws {
        try useRealDaemon()
        connect()
        let first = try XCTUnwrap(manager.queueDaemon)
        manager.queue.disconnect()
        manager.appVersion = "99.0.0"
        manager.startQueue()
        XCTAssertTrue(restarted(from: first.process))
        // The new one is as old: no second time, only the notice.
        let second = manager.queueDaemon
        XCTAssertFalse(waitUntil(1.5) { self.manager.restartingQueue })
        XCTAssertEqual(manager.queueDaemon, second)
        XCTAssertTrue(manager.queueIsOld)
    }

    func testAnOldQueueThatDownloadsWaitsForThePerson() throws {
        try useRealDaemon()
        connect()
        let first = try XCTUnwrap(manager.queueDaemon)
        _ = try add("slow.bin")
        manager.queue.disconnect()
        manager.appVersion = "99.0.0"
        connect()
        XCTAssertFalse(waitUntil(1) { self.manager.restartingQueue })
        XCTAssertEqual(manager.queueDaemon, first)
        XCTAssertTrue(manager.queueIsOld)

        // The old version stays until a restart, so it must not hide an error.
        manager.queueLacksTorrent = true
        XCTAssertEqual(manager.queueProblem, .old(version: first.version))
        manager.queueError = "It did not stop."
        XCTAssertEqual(manager.queueProblem, .error("It did not stop."))
        manager.queueError = nil
        manager.appVersion = first.version
        XCTAssertEqual(manager.queueProblem, .noTorrent)
        manager.queueLacksTorrent = false
        XCTAssertNil(manager.queueProblem)
        manager.queue.disconnect()
        manager.queueError = "x"
        manager.queueState = .unavailable("Stopped.")
        XCTAssertEqual(manager.queueProblem, .unavailable("Stopped."))
        manager.fileNotice = "It stayed."
        XCTAssertEqual(manager.queueProblem, .error("x"))
        manager.dismissNotice()
        XCTAssertEqual(manager.queueProblem, .error("It stayed."))
        manager.dismissNotice()
        XCTAssertEqual(manager.queueProblem, .unavailable("Stopped."))
    }

    /// A daemon the app started died before it answered; another program's,
    /// started later, is not the app's.
    func testAQueueStartedAfterTheAppsOneDiedIsNotTheApps() throws {
        try useRealDaemon()
        let real = manager.queue.launch
        manager.queue.launch = { ("/usr/bin/true", real().environment) } // ends well, and nothing answers
        manager.startQueue()
        XCTAssertTrue(waitUntil { if case .unavailable = self.manager.queueState { return true } else { return false } })
        try kget("daemon")
        XCTAssertTrue(waitUntil(30) { self.manager.queueState == .connected })
        XCTAssertFalse(manager.startedQueueDaemon)
    }

    func testTheNoticeStaysWhenAFrozenDaemonDidNotRestart() throws {
        try useRealDaemon()
        connect()
        let pid = try XCTUnwrap(daemonPid())
        manager.settingNotices[.limit] = SettingNotice(message: "", canRestart: true)
        manager.queue.replyTimeout = 1
        kill(pid, SIGSTOP)
        manager.restartQueue(useFolder: false)
        XCTAssertTrue(waitUntil(40) { !self.manager.restartingQueue })
        XCTAssertTrue(waitUntil { self.manager.queueStatus == "Not available" }, manager.queueStatus)
        kill(pid, SIGCONT)
        XCTAssertTrue(waitUntil(30) { self.manager.queueState == .connected })
        XCTAssertEqual(daemonPid(), pid)
        XCTAssertTrue(waitUntil { self.manager.queueError?.contains("was not restarted") == true })
        XCTAssertNotNil(manager.settingNotices[.limit])
    }

    func testSettingsKeptOnlyInTheAppAreWrittenBeforeTheQueueStarts() throws {
        try useRealDaemon()
        try FileManager.default.removeItem(at: dir.appendingPathComponent("config.json"))
        let folder = try newFolder("mine")
        manager.defaultDownloadPath = folder
        manager.speedLimitKBPerSecond = "300"
        connect()
        XCTAssertNil(manager.folderNotice)
        let saved = try config()
        XCTAssertEqual((saved["daemon"] as? [String: Any])?["download_dir"] as? String, folder.path)
        XCTAssertEqual((saved["bandwidth"] as? [String: Any])?["limit"] as? Int, 300 * 1024)
    }

    func testAFolderSetElsewhereIsNotReplacedButShown() throws {
        try useRealDaemon()
        let mine = try newFolder("mine")
        manager.defaultDownloadPath = mine
        connect()
        XCTAssertEqual(manager.defaultDownloadPath, mine)
        XCTAssertEqual((try config()["daemon"] as? [String: Any])?["download_dir"] as? String,
                       dir.appendingPathComponent("dl").path)
        XCTAssertEqual(manager.folderNotice?.canRestart, true)
    }

    func testAnUnfinishedChangeIsWrittenTheNextTime() throws {
        try useRealDaemon()
        manager.settingDelay = 60 // the app quits before
        manager.speedLimitKBPerSecond = "5"
        manager.sharedSettingChanged(.limit)
        try write(config: ["bandwidth": ["limit": 1]])
        let next = DownloadManager()
        next.kgetBinaryPath = manager.kgetBinaryPath
        XCTAssertEqual(next.speedLimitKBPerSecond, "5")
        next.syncSharedSettings()
        XCTAssertTrue(isSaved(.limit))
        XCTAssertEqual((try config()["bandwidth"] as? [String: Any])?["limit"] as? Int, 5 * 1024)
    }

    func testTheAutomaticRefererStaysOffInTheAppAndInTheDaemon() throws {
        try useRealDaemon()
        connect()
        func referers(_ name: String) -> Set<String> {
            let log = (try? String(contentsOf: dir.appendingPathComponent("referers"), encoding: .utf8)) ?? ""
            return Set(log.split(separator: "\n").filter { $0.hasPrefix("/\(name) ") }.map { String($0.split(separator: " ")[1]) })
        }
        _ = try add("fast-on.bin", until: .completed)
        XCTAssertEqual(referers("fast-on.bin"), ["http://127.0.0.1:\(port)/"])

        manager.autoReferer = false
        manager.sharedSettingChanged(.referer)
        XCTAssertTrue(isSaved(.referer))
        XCTAssertNil(manager.settingNotices[.referer])
        XCTAssertEqual((try config()["optimization"] as? [String: Any])?["auto_referer"] as? Bool, false)
        _ = try add("fast-queue.bin", until: .completed)
        XCTAssertEqual(referers("fast-queue.bin"), ["None"])

        // The app opens again.
        manager.queue.disconnect()
        manager = DownloadManager()
        manager.showNotifications = false
        manager.settingDelay = 0.05
        manager.kgetBinaryPath = { [binary] in binary }
        XCTAssertFalse(manager.autoReferer)
        connect()
        manager.syncSharedSettings()
        XCTAssertFalse(manager.autoReferer)
        XCTAssertTrue(manager.startDownload(url: "http://127.0.0.1:\(port)/fast-app.bin",
                                            outputPath: dir.appendingPathComponent("dl").path))
        XCTAssertTrue(waitUntil { self.row("fast-app.bin")?.status == .completed })
        XCTAssertEqual(referers("fast-app.bin"), ["None"])

        manager.autoReferer = true
        manager.sharedSettingChanged(.referer)
        XCTAssertTrue(isSaved(.referer))
        _ = try add("fast-again.bin", until: .completed)
        XCTAssertEqual(referers("fast-again.bin"), ["http://127.0.0.1:\(port)/"])
    }

    func testALinkIsTheSameWithItsSecretHidden() {
        for (sent, job) in [
            ("https://h/a?token=x&v=2", "https://h/a?token=***&v=2"),
            ("https://u:p@H:443/a?v=2&sig=ab%2Bc==", "https://h/a?v=2&sig=***"),
            ("https://h/a?q=eyJhbGci.x.y", "https://h/a?q=eyJ***"),
            ("https://h/a?token=x#top", "https://h/a?token=***#top"),
            ("https://h/a#access_token=x&v=1", "https://h/a#access_token=***&v=1"),
            ("https://h/a?next=%2Fd%3Ftoken%3Dx&v=1", "https://h/a?next=%2Fd%3Ftoken%3D***&v=1"),
            ("https://h/a?token=x%26y%3Bz&v=1", "https://h/a?token=***&v=1"),
            ("https://h/a (1).zip?token=x", "https://h/a%20(1).zip?token=***"),
        ] { XCTAssertTrue(DownloadManager.sameLink(sent, job), sent) }
        for (sent, job) in [
            ("https://h/a?token=x&v=3", "https://h/a?token=***&v=2"),
            ("https://h/b?token=x", "https://h/a?token=***"),
            ("https://h/a?key=x", "https://h/a?key=y"),
            ("https://h/a?key=x&v=1", "https://h/a?key=***"),
            ("https://h/a?key=x&v=1&v=2", "https://h/a?key=***&v=2"),
        ] { XCTAssertFalse(DownloadManager.sameLink(sent, job), sent) }
    }

    /// Took 12 s with a regular expression, on the main thread.
    func testALinkMadeToBeSlowIsComparedAtOnce() {
        let value = String(repeating: "x%26token%3D", count: 25)
        for count in [5, 40] {
            let parameters = Array(repeating: "token=\(value)", count: count).joined(separator: "&")
            let hidden = Array(repeating: "token=***", count: count).joined(separator: "&")
            let nested = Array(repeating: "***", count: 40).joined(separator: "%26token%3D")
            let start = Date()
            XCTAssertTrue(DownloadManager.sameLink("https://h/a?\(parameters)&v=1", "https://h/a?\(hidden)&v=1"))
            XCTAssertFalse(DownloadManager.sameLink("https://h/a?\(parameters)&v=1", "https://h/a?\(hidden)&v=2"))
            XCTAssertFalse(DownloadManager.sameLink("https://h/a?u=\(value)\(value)!", "https://h/a?u=\(nested)?"))
            XCTAssertLessThan(Date().timeIntervalSince(start), 0.5, "\(count) parameters")
        }
    }

    func testTheSecretsOfOneParameterAreComparedInOrder() {
        for (sent, same) in [("x-y-z", true), ("x--y-z", true), ("x-y-", false), ("-y-z", false), ("x-z", false),
                             ("x-y-y-z", true)] {
            XCTAssertEqual(DownloadManager.sameLink("https://h/a?q=\(sent)", "https://h/a?q=***-y-***"), same, sent)
        }
        XCTAssertTrue(DownloadManager.sameLink("https://h/a?q=ab", "https://h/a?q=******"))
        XCTAssertFalse(DownloadManager.sameLink("https://h/a?q=a", "https://h/a?q=******"))
        XCTAssertFalse(DownloadManager.sameLink("https://h/a?q=", "https://h/a?q=***"))
    }

    /// After the app opens again, only *** is known of the secret: another one
    /// may be another file.
    func testAnotherSecretIsNotTakenForADownloadInTheList() throws {
        try useRealDaemon()
        connect()
        func link(_ key: String) -> String { "http://127.0.0.1:\(port)/slow1.bin?key=\(key)" }
        let folder = dir.appendingPathComponent("dl").path
        XCTAssertTrue(manager.startDownload(url: link("one"), outputPath: folder))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.queueJobId != nil })
        XCTAssertFalse(manager.startDownload(url: link("one"), outputPath: folder), "the app still knows the whole link")
        manager.pauseDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .paused })

        // The app opens again.
        manager.queue.disconnect()
        manager = DownloadManager()
        manager.showNotifications = false
        manager.kgetBinaryPath = { [binary] in binary }
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        manager.pasteboard = board
        connect()
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .paused })
        XCTAssertNil(manager.downloads[0].wholeURL)
        XCTAssertTrue(manager.downloads[0].url.hasSuffix("?key=***"), manager.downloads[0].url)

        board.clearContents()
        board.setString(link("two"), forType: .string)
        manager.checkClipboard()
        XCTAssertTrue(waitUntil { self.manager.clipboardDetectedURL == link("two") })

        XCTAssertTrue(manager.startDownload(url: link("two"), outputPath: folder), manager.lastStartError ?? "")
        XCTAssertTrue(waitUntil { self.manager.downloads.count == 2 && self.manager.downloads.allSatisfy { $0.queueJobId != nil } })
        XCTAssertEqual(Set(manager.downloads.map(\.fullFilePath)).count, 2, "each has its own file")
        XCTAssertFalse(manager.startDownload(url: link("two"), outputPath: folder), "this one is surely the same")
        XCTAssertEqual(try daemonJobs().count, 2)
    }

    /// The answer to `submit` may still have the name of another download.
    func testARowTakesTheFileNameItStartsWith() {
        func add(_ id: Int, _ kind: String, _ output: String) {
            manager.showJob(["id": id, "state": "queued", "protocol": kind,
                             "job": ["url": "https://h/\(id)/a.zip", "output": output]])
        }
        func start(_ id: Int, _ output: String) {
            manager.queue.onEvent?(["id": id, "type": "download", "event": ["event": "started", "output": output]])
        }
        add(1, "http", "/d/a.zip")
        start(1, "/d/a (1).zip")
        XCTAssertEqual(manager.downloads[0].fullFilePath, "/d/a (1).zip")
        XCTAssertEqual(manager.downloads[0].filename, "a (1).zip")
        for output in ["", "/d/"] { // a folder is not the file
            start(1, output)
            XCTAssertEqual(manager.downloads[0].fullFilePath, "/d/a (1).zip")
        }
        add(2, "torrent", "/d/")
        let before = manager.downloads[0].fullFilePath
        start(2, "/d/x")
        XCTAssertEqual(manager.downloads[0].fullFilePath, before, "a torrent has a folder")
    }

    func testTheAppShowsNoSecretBeforeTheEngineHidesIt() {
        LinkSecrets.areHidden = true
        defer { LinkSecrets.areHidden = true }
        XCTAssertEqual(LinkSecrets.shown("https://u:p@h/a.zip?token=abc&v=1"), "https://h/a.zip?…")
        XCTAssertEqual(LinkSecrets.shown("https://h/a.zip#access_token=abc"), "https://h/a.zip#…")
        for link in ["https://h/a.zip", "https://h/a?1", "magnet:?xt=urn:btih:abc"] {
            XCTAssertEqual(LinkSecrets.shown(link), link)
        }
        let links = (1...3).map { "https://h/a?page=\($0)&token=abc" }
        XCTAssertEqual(LinkSecrets.shown(links[1], among: links), "https://h/a?page=2&token=…")
        LinkSecrets.areHidden = false
        XCTAssertEqual(LinkSecrets.shown("https://h/a.zip?token=abc"), "https://h/a.zip?token=abc")
    }

    func testALinkWithASecretRunsOnceAndAsksForTheLinkToRunAgain() throws {
        try useRealDaemon()
        connect()
        manager.pasteboard = NSPasteboard(name: NSPasteboard.Name("kget-test-\(UUID().uuidString)"))
        defer { manager.pasteboard.releaseGlobally() }
        let link = "http://127.0.0.1:\(port)/slow.bin?token=abc&v=1"
        let folder = dir.appendingPathComponent("dl").path
        XCTAssertTrue(manager.startDownload(url: link, outputPath: folder))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .downloading })
        XCTAssertEqual(manager.downloads.count, 1)
        XCTAssertTrue(manager.downloads[0].shownURL.hasSuffix("slow.bin?token=***&v=1"), manager.downloads[0].shownURL)
        manager.copyURL(manager.downloads[0])
        XCTAssertEqual(manager.pasteboard.string(forType: .string), link, "still whole here")
        XCTAssertFalse(manager.downloads[0].linkSecretRemoved)
        // Another secret may be another file.
        XCTAssertFalse(manager.startDownload(url: link, outputPath: folder))
        XCTAssertTrue(manager.startDownload(url: link.replacingOccurrences(of: "abc", with: "xyz"), outputPath: folder))
        XCTAssertTrue(waitUntil(60) { self.manager.downloads.filter { $0.status == .completed }.count == 2 }, "\(manager.downloads)")
        // The daemon that ran them still has the links; the next one does not.
        XCTAssertFalse(manager.downloads.contains(where: \.linkSecretRemoved))
        manager.restartQueue(useFolder: false)
        XCTAssertTrue(waitUntil(30) { self.manager.downloads.allSatisfy(\.linkSecretRemoved) }, "\(manager.downloads)")
        XCTAssertTrue(waitUntil(30) { self.manager.queueState == .connected })

        manager.repeatDownload(manager.downloads[0])
        XCTAssertEqual(manager.needsLinkFor, manager.downloads[0].filename)
        manager.needsLinkFor = nil
        manager.retryDownload(manager.downloads[1])
        XCTAssertEqual(manager.needsLinkFor, manager.downloads[1].filename)
        XCTAssertEqual(try daemonJobs().count, 2)
        manager.pasteboard.clearContents()
        manager.pasteboard.setString(link, forType: .string)
        manager.pasteMissingLink()
        XCTAssertEqual(manager.incomingLink, link)
        XCTAssertNil(manager.needsLinkFor)

        manager.loadHistory()
        XCTAssertTrue(waitUntil { self.manager.historyEntries.count == 2 })
        XCTAssertTrue(manager.historyEntries.allSatisfy { $0.linkSecretRemoved == true && $0.url.contains("token=***") })
    }

    func testTurningOnTheHidingOfSecretsCleansAndSaysHowMany() throws {
        try useRealDaemon()
        try write(config: ["daemon": ["download_dir": dir.appendingPathComponent("dl").path],
                           "privacy": ["hide_link_secrets": false]])
        connect()
        XCTAssertFalse(manager.hideLinkSecrets)
        XCTAssertTrue(manager.startDownload(url: "http://127.0.0.1:\(port)/fast.bin?token=abc",
                                            outputPath: dir.appendingPathComponent("dl").path))
        XCTAssertTrue(waitUntil { self.manager.downloads.first?.status == .completed })
        let row = manager.downloads[0]
        XCTAssertTrue(row.shownURL.hasSuffix("token=abc") && !row.linkSecretRemoved)

        manager.startHidingLinkSecrets()
        XCTAssertTrue(waitUntil { self.manager.hideLinkSecrets })
        XCTAssertTrue(isSaved(.hideSecrets))
        XCTAssertTrue(waitUntil { self.manager.cleanedLinks > 0 })
        XCTAssertTrue(manager.cleanedLinksText.contains("1 old link"), manager.cleanedLinksText)
        XCTAssertTrue(waitUntil { self.manager.historyEntries.first?.linkSecretRemoved == true })
        manager.refreshJob(try XCTUnwrap(row.queueJobId))
        XCTAssertTrue(waitUntil { self.manager.downloads[0].shownURL.hasSuffix("token=***") })
        XCTAssertEqual(manager.downloads.map(\.id), [row.id], "the same row")

        manager.cleanedLinksSeen()
        manager.countCleanedLinks()
        manager.settingWrites.sync {}
        RunLoop.main.run(until: Date().addingTimeInterval(0.2))
        XCTAssertEqual(manager.cleanedLinks, 0, "told once")
    }

    // MARK: Hiding secrets, with downloads already saved

    /// The list as it is on the disk, whatever the app has in memory.
    private func listFile(_ defaults: String) -> String {
        String(decoding: (try? Data(contentsOf: URL(fileURLWithPath: defaults + ".plist"))) ?? Data(), as: UTF8.self)
    }

    private static let sure = #"{"v":1,"event":"privacy","hide_link_secrets":true,"link_secrets_cleaned":0,"setting_sure":true}"#
    private static let unsure = sure.replacingOccurrences(of: #""setting_sure":true"#, with: #""setting_sure":false"#)
    private static let isSet = #"{"v":1,"event":"config","key":"privacy.hide_link_secrets","value":true}"#

    /// A kget that answers `config set` and `config privacy`, and runs `download`.
    private func useFake(set: String, privacy: String, download: String = "") throws {
        let file = dir.appendingPathComponent("fake-\(UUID().uuidString)")
        try """
        #!/bin/sh
        case "$1 $2" in
        "config set") \(set);;
        "config privacy") echo '\(privacy)';;
        *) \(download);;
        esac
        """.write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        manager.kgetBinaryPath = { file.path }
    }

    /// Paused, as it is after a run with the setting off.
    private func wholeRow(_ link: String) -> Download {
        var row = Download(id: UUID(), url: link, outputPath: dir.path, fullFilePath: dir.path + "/a.bin",
                           status: .paused, progress: 5, speed: "", eta: "")
        (row.engineURL, row.engineURLIsWhole) = (link, true)
        return row
    }

    func testHidingSecretsCleansTheSavedDownloadsAtOnce() throws {
        try useRealDaemon()
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        try write(config: ["privacy": ["hide_link_secrets": false]])
        manager.syncSharedSettings()
        XCTAssertFalse(manager.hideLinkSecrets)
        manager.resumeAfterUpdate(defaults: defaults)
        let own = try newFolder("own"), link = "http://127.0.0.1:\(port)/slow.bin?token=s3cret"
        XCTAssertTrue(manager.startDownload(url: link, outputPath: own.path, advanced: false))
        XCTAssertTrue(waitUntil { self.listFile(name).contains("s3cret") })

        manager.startHidingLinkSecrets()
        XCTAssertFalse(manager.hideLinkSecrets, "not before the engine saved it")
        XCTAssertTrue(waitUntil { self.manager.hideLinkSecrets })
        XCTAssertEqual((try config()["privacy"] as? [String: Any])?["hide_link_secrets"] as? Bool, true)
        XCTAssertTrue(waitUntil { !self.listFile(name).contains("s3cret") })
        XCTAssertTrue(listFile(name).contains("slow.bin"))
        XCTAssertFalse(manager.downloads[0].shownURL.contains("s3cret"))
        XCTAssertEqual(manager.downloads[0].status, .downloading, "it goes on")
        let id = manager.downloads[0].id
        manager.pauseDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { !self.manager.hasProcess(id) })
        XCTAssertFalse(listFile(name).contains("s3cret"))

        // Off again: nothing comes back, and the row still asks for its link.
        manager.hideLinkSecrets = false
        manager.sharedSettingChanged(.hideSecrets)
        XCTAssertTrue(waitUntil { (try? self.config()["privacy"] as? [String: Any])?["hide_link_secrets"] as? Bool == false })
        manager.resumeDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { self.manager.downloads[0].status == .downloading && self.manager.hasProcess(id) })
        XCTAssertTrue(listFile(name).contains("slow.bin"))
        XCTAssertFalse(listFile(name).contains("s3cret"))
        let copy = dir.path + "/prefs-copy", kept = try XCTUnwrap(UserDefaults(suiteName: copy)), next = DownloadManager()
        defer { kept.removePersistentDomain(forName: copy) }
        kept.set(defaults.data(forKey: "downloadsToResumeAfterUpdate"), forKey: "downloadsToResumeAfterUpdate")
        next.kgetBinaryPath = { nil }
        next.resumeAfterUpdate(defaults: kept)
        XCTAssertEqual(next.downloads.map(\.asksForLink), [true])
        next.retryDownload(try XCTUnwrap(next.downloads.first))
        XCTAssertEqual(next.needsLinkFor, "slow.bin")

        // The link is whole in memory.
        XCTAssertTrue(waitUntil { self.manager.downloads[0].status == .completed }, "\(manager.downloads[0])")
        XCTAssertEqual(try Data(contentsOf: own.appendingPathComponent("slow.bin")).count, 1 << 20)
    }

    func testNothingIsCleanedUntilTheEngineSavedTheSetting() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        manager.hideLinkSecrets = false
        manager.resumeAfterUpdate(defaults: defaults)
        manager.downloads = [wholeRow("https://example.com/a.bin?token=s3cret")]
        XCTAssertTrue(listFile(name).contains("s3cret"))
        for answer in ["exit 1", "echo", "echo '{\"v\":1,\"event\":\"error\",\"message\":\"no\"}'"] {
            try useFake(set: answer, privacy: Self.sure)
            manager.startHidingLinkSecrets()
            XCTAssertTrue(waitUntil { !self.manager.isHidingLinkSecrets }, answer)
            XCTAssertFalse(manager.hideLinkSecrets, answer)
            XCTAssertEqual(manager.settingNotices[.hideSecrets]?.message.hasPrefix("Not turned on: "), true, answer)
            XCTAssertTrue(listFile(name).contains("s3cret"), answer)
        }

        // Late: as before until it answers.
        let go = dir.path + "/go"
        try useFake(set: "until [ -e '\(go)' ] || ! kill -0 $PPID; do sleep 0.02; done; echo '\(Self.isSet)'", privacy: Self.unsure)
        manager.startHidingLinkSecrets()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        XCTAssertTrue(manager.isHidingLinkSecrets)
        XCTAssertFalse(manager.hideLinkSecrets)
        XCTAssertTrue(listFile(name).contains("s3cret"))
        try Data().write(to: URL(fileURLWithPath: go))
        XCTAssertTrue(waitUntil { self.manager.hideLinkSecrets && !self.manager.isHidingLinkSecrets })
        XCTAssertNil(manager.settingNotices[.hideSecrets])

        // On, but not sure: the old one stays whole, a new one is not saved so.
        manager.settingWrites.sync {}
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        manager.downloads.append(wholeRow("https://example.com/b.bin?token=n3w"))
        XCTAssertTrue(listFile(name).contains("s3cret"))
        XCTAssertTrue(listFile(name).contains("b.bin"))
        XCTAssertFalse(listFile(name).contains("n3w"))

        // Sure the next time the app opens.
        try useFake(set: "exit 1", privacy: Self.sure)
        let path = manager.kgetBinaryPath(), next = DownloadManager()
        manager.keepsPausedIn = nil // that app ended
        next.kgetBinaryPath = { path }
        next.resumeAfterUpdate(defaults: defaults)
        XCTAssertTrue(waitUntil { !self.listFile(name).contains("s3cret") })
        XCTAssertTrue(listFile(name).contains("a.bin"))
        XCTAssertEqual(next.downloads.count, 2)
    }

    /// Its kget started with the setting off, and says so when it is on.
    func testARunThatStartedBeforeTheChangeIsNotTakenAsHidden() throws {
        let name = dir.path + "/prefs", defaults = try XCTUnwrap(UserDefaults(suiteName: name)), go = dir.path + "/go"
        defer { defaults.removePersistentDomain(forName: name) }
        let link = "https://example.com/a.bin?token=s3cret"
        try useFake(set: "echo '\(Self.isSet)'", privacy: Self.sure, download: """
            trap 'exit 130' INT; until [ -e '\(go)' ] || ! kill -0 $PPID; do sleep 0.02; done
            echo '{"v":1,"event":"started","url":"\(link)","protocol":"http","output":""}'
            echo '{"v":1,"event":"progress","bytes":300,"total":1000,"percent":30}'
            while kill -0 $PPID 2>/dev/null; do sleep 0.05; done
            """)
        manager.hideLinkSecrets = false
        manager.resumeAfterUpdate(defaults: defaults)
        XCTAssertTrue(manager.startDownload(url: link, outputPath: dir.path, advanced: false))
        XCTAssertTrue(waitUntil { self.manager.downloads.first.map { self.manager.hasProcess($0.id) } == true })
        manager.startHidingLinkSecrets()
        XCTAssertTrue(waitUntil { self.manager.hideLinkSecrets })
        try Data().write(to: URL(fileURLWithPath: go))
        XCTAssertTrue(waitUntil { self.manager.downloads[0].progress == 30 })
        XCTAssertTrue(listFile(name).contains("a.bin"))
        XCTAssertFalse(listFile(name).contains("s3cret"))
        XCTAssertFalse(manager.downloads[0].shownURL.contains("s3cret"))
        manager.cancelDownload(manager.downloads[0])
        XCTAssertTrue(waitUntil { !self.manager.hasProcess(self.manager.downloads[0].id) })
    }

    func testTheRefererSetElsewhereIsTakenOver() throws {
        try write(config: ["optimization": ["auto_referer": false]])
        manager.syncSharedSettings()
        XCTAssertFalse(manager.autoReferer)
        try write(config: [:])
        manager.syncSharedSettings()
        XCTAssertTrue(manager.autoReferer)
    }

    func testAChangeOfAnotherProgramIsTakenOver() throws {
        try write(config: ["bandwidth": ["limit": 1500], "ytdlp_path": "/x/yt-dlp"])
        manager.syncSharedSettings()
        XCTAssertEqual(manager.speedLimitKBPerSecond, "2")
        XCTAssertEqual(manager.ytdlpPath, "/x/yt-dlp")
        try write(config: ["bandwidth": ["limit": NSNull()]])
        manager.syncSharedSettings()
        XCTAssertEqual(manager.speedLimitKBPerSecond, "")
        XCTAssertEqual(manager.ytdlpPath, "")
        // A half-edited file says nothing.
        manager.speedLimitKBPerSecond = "7"
        try Data("{".utf8).write(to: dir.appendingPathComponent("config.json"))
        manager.syncSharedSettings()
        XCTAssertEqual(manager.speedLimitKBPerSecond, "7")
    }

    func testOnlyTheLastOfManyChangesIsWritten() throws {
        try useFake(#"{"v":1,"event":"config","key":"bandwidth.limit","value":1,"daemon":"not_running"}"#)
        manager.settingDelay = 0.3
        for text in ["1", "12", "123"] {
            manager.speedLimitKBPerSecond = text
            manager.sharedSettingChanged(.limit)
        }
        XCTAssertTrue(isSaved(.limit))
        XCTAssertEqual(try String(contentsOf: dir.appendingPathComponent("calls"), encoding: .utf8),
                       "config set --json -- bandwidth.limit 125952\n")
    }

    func testAnErrorIsShownAndTheChangeStaysPending() throws {
        try useFake(#"{"v":1,"event":"error","code":"config_unreadable","message":"bad file","retryable":false}"#)
        manager.sharedSettingChanged(.ytdlp)
        XCTAssertTrue(waitUntil { self.manager.settingNotices[.ytdlp] != nil })
        XCTAssertEqual(manager.settingNotices[.ytdlp],
                       SettingNotice(message: "Not saved for the download queue: bad file", canRestart: false))
        XCTAssertEqual(SharedSetting.ytdlp.sync, .pending)
    }

    func testNoticesFollowTheDaemonField() throws {
        func notice(_ rest: String) throws -> SettingNotice? {
            DownloadManager.notice(for: try XCTUnwrap(KEvent(line: #"{"v":1,"event":"config",\#(rest)}"#)))
        }
        XCTAssertNil(try notice(#""key":"ytdlp_path","daemon":"reloaded""#))
        XCTAssertNil(try notice(#""key":"ytdlp_path","daemon":"not_running""#))
        XCTAssertNil(try notice(#""key":"daemon.download_dir","daemon":"restart_required""#))
        XCTAssertEqual(try notice(#""key":"ytdlp_path","daemon":"restart_required""#)?.canRestart, true)
        XCTAssertEqual(try notice(#""key":"ytdlp_path","daemon":"failed","daemon_message":"why""#)?.message,
                       "Saved, but the download queue does not use it yet (why).")
        XCTAssertEqual(DownloadManager.notice(for: nil)?.canRestart, false)
    }

    func testInsideAFolder() throws {
        let folder = try newFolder("a"), sub = try newFolder("a/b"), similar = try newFolder("ab")
        try FileManager.default.createSymbolicLink(at: dir.appendingPathComponent("link"), withDestinationURL: folder)
        XCTAssertTrue(DownloadManager.isInside(folder.path, folder.path))
        XCTAssertTrue(DownloadManager.isInside(sub.path, dir.appendingPathComponent("link").path))
        XCTAssertFalse(DownloadManager.isInside(similar.path, folder.path))
        XCTAssertFalse(DownloadManager.isInside(folder.path, sub.path))
    }

    func testAnAbsurdSpeedLimitDoesNotCrash() {
        manager.speedLimitKBPerSecond = "9223372036854775807"
        XCTAssertNil(manager.speedLimitBytesPerSecond())
    }
}

/// Answers the questions of quitting. With `waits` false, gives up as soon as
/// there is something to wait for.
final class FakePerson: QuitPrompts {
    private let choice: QuitChoice, waits: Bool, limit: TimeInterval
    private(set) var asked: [String] = [], texts: [String] = [], lastText = ""

    init(_ choice: QuitChoice, waits: Bool = true, limit: TimeInterval = 60) {
        self.choice = choice
        self.waits = waits
        self.limit = limit
        // As NSApplication does; there is none in the tests.
        CFRunLoopAddCommonMode(CFRunLoopGetMain(), CFRunLoopMode(RunLoop.Mode.modalPanel.rawValue as CFString))
    }

    func ask(queued: Int, own: Int, signIn: Int) -> QuitChoice {
        asked.append("\(queued) \(own)" + (signIn > 0 ? " sign-in \(signIn)" : ""))
        return choice
    }

    func wait(_ title: String, left: @escaping () -> Int, text: @escaping (Int) -> String) -> Bool {
        let end = Date().addingTimeInterval(limit)
        var count = left()
        if count > 0 { texts.append(text(count)) }
        while count > 0 {
            lastText = text(count)
            if !waits || Date() > end { return false }
            // The mode the app's own windows wait in.
            RunLoop.main.run(mode: .modalPanel, before: Date().addingTimeInterval(0.01))
            count = left()
        }
        return true
    }
}
