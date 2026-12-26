import XCTest
@testable import KGet

/// The app's list against a real `kget daemon`, given by KGET_TEST_BIN (CI
/// builds it; without it these tests are skipped). Everything lives in a
/// temporary folder: the person's queue and settings are never touched.
final class DaemonQueueTests: XCTestCase {
    private var dir: URL!
    private var binary = ""
    private var manager: DownloadManager!
    private var server: Process?
    private var port = 0

    /// Sends 1 MB in about 4 s, and honours Range so a paused job continues.
    private static let slowServer = """
    import http.server, socketserver, time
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

        manager = DownloadManager()
        manager.showNotifications = false // it aborts outside an app bundle
        manager.queue.retryInterval = 0.2
    }

    override func tearDownWithError() throws {
        manager.queue.disconnect()
        if let pid = daemonPid() { kill(pid, SIGCONT); kill(pid, SIGKILL) }
        server?.terminate()
        unsetenv("KGET_RUNTIME_DIR")
        try? FileManager.default.removeItem(at: dir)
    }

    // MARK: - Helpers

    private func useRealDaemon() throws {
        guard let path = ProcessInfo.processInfo.environment["KGET_TEST_BIN"] else {
            throw XCTSkip("set KGET_TEST_BIN to a kget binary to run the daemon tests")
        }
        binary = path
        manager.kgetBinaryPath = { path }
        let python = Process(), output = Pipe()
        python.executableURL = URL(fileURLWithPath: "/usr/bin/env")
        python.arguments = ["python3", "-c", Self.slowServer]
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
        python.arguments = ["python3", "-c", other, dir.path]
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

    func testDeletingAJobKeepsAFileThatWasThereBeforeIt() throws {
        try useRealDaemon()
        connect()
        let saved = dir.appendingPathComponent("dl/fast.bin")
        try Data("mine".utf8).write(to: saved)
        try kget("queue", "add", "--no-clobber", "http://127.0.0.1:\(port)/fast.bin")
        XCTAssertTrue(waitUntil { self.row("fast.bin")?.status == .completed })
        manager.deleteDownload(row("fast.bin")!, deleteFile: true)
        XCTAssertTrue(waitUntil { self.row("fast.bin") == nil && self.manager.queueError != nil })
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

        var later = job(.pending)
        XCTAssertNil(later.startsAt)
        later.scheduledAt = Date().addingTimeInterval(3600)
        XCTAssertNotNil(later.startsAt)
    }
}
