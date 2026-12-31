import XCTest
@testable import KGet

final class ZipPreviewTests: KGetTestCase {
    private var folder: URL!

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("kget-zip-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try FileManager.default.removeItem(at: folder)
    }

    /// A stand-in for kget-bin that runs `script`.
    private func engine(_ script: String) throws -> String {
        let file = folder.appendingPathComponent("kget-bin")
        try "#!/bin/sh\n\(script)\n".write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: file.path)
        return file.path
    }

    private func wait(_ preview: ZipPreview, file: StaticString = #filePath, line: UInt = #line) {
        let limit = Date().addingTimeInterval(10)
        while preview.state == .loading, Date() < limit {
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        }
        XCTAssertNotEqual(preview.state, .loading, "still loading", file: file, line: line)
    }

    private func contents(_ json: String) throws -> ZipContents {
        try XCTUnwrap(ZipContents(XCTUnwrap(KEvent(line: json))))
    }

    func testListsTheFilesOfTheEvent() throws {
        let zip = try contents(#"{"v":1,"event":"zip_preview","files":2,"size":2500,"compressed_size":1000,"new":1,"entries":[{"name":"docs/","uncompressed_size":0,"compressed_size":0,"is_directory":true},{"name":"docs/a.txt","uncompressed_size":2000,"compressed_size":900,"is_directory":false},{"name":"b.txt","uncompressed_size":500,"compressed_size":100,"is_directory":false}]}"#)
        XCTAssertEqual(zip.entries.map(\.name), ["docs/a.txt", "b.txt"])
        XCTAssertEqual(zip.entries.map(\.size), [2000, 500])
        XCTAssertEqual(zip.size, 2500)
        XCTAssertTrue(zip.summary.hasPrefix("2 files, "), zip.summary)
    }

    func testHostileNamesAndSizesAreSafeToShow() throws {
        let zip = try contents(#"{"v":1,"event":"zip_preview","size":18446744073709551615,"compressed_size":0,"entries":[{"name":"a\u202Egpj.exe\nb","uncompressed_size":18446744073709551615,"is_directory":false}]}"#)
        XCTAssertEqual(zip.entries[0].name, "a\u{FFFD}gpj.exe\u{FFFD}b")
        XCTAssertEqual(zip.entries[0].size, .max)
        XCTAssertEqual(zip.size, .max)
    }

    func testJoinersInNamesAreKept() {
        for name in ["\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}.txt", "a\u{200D}b.txt"] {
            // Scalars: String equality would hide a change of form.
            XCTAssertEqual(Array(ZipContents.visible(name).unicodeScalars), Array(name.unicodeScalars))
        }
    }

    func testEmptyZip() throws {
        XCTAssertEqual(try contents(#"{"v":1,"event":"zip_preview","files":0,"size":0,"compressed_size":0,"entries":[]}"#).summary,
                       "This ZIP has no files.")
    }

    func testOnlyHTTPLinksToAZipAreOffered() {
        for link in ["https://h/a.zip", " http://h/A.ZIP?token=1#x\n"] {
            XCTAssertTrue(ZipPreview.isAvailable(for: link), link)
        }
        for link in ["", "https://h/a.iso", "https://h/?f=a.zip", "ftp://h/a.zip", "/tmp/a.zip", "magnet:?dn=a.zip"] {
            XCTAssertFalse(ZipPreview.isAvailable(for: link), link)
        }
    }

    func testRunsTheEngineWithTheLink() throws {
        let args = folder.appendingPathComponent("args").path
        let preview = ZipPreview()
        preview.load(" https://h/a.zip\n", binary: try engine(
            #"printf '%s\n' "$@" > '\#(args)'; echo '{"v":1,"event":"zip_preview","files":0,"size":0,"compressed_size":0,"entries":[]}'"#),
                     environment: [:])
        wait(preview)
        guard case .loaded = preview.state else { return XCTFail("\(preview.state)") }
        XCTAssertEqual(try String(contentsOfFile: args, encoding: .utf8), "--preview-zip\n--jsonl\n--\nhttps://h/a.zip\n")
    }

    func testErrorsComeFromTheErrorEvent() throws {
        let preview = ZipPreview()
        preview.load("https://h/a.zip", binary: try engine(
            #"echo 'text for people'; echo '{"v":1,"event":"error","code":"zip_preview_failed","message":"Not a ZIP","retryable":false}'; exit 1"#),
                     environment: [:])
        wait(preview)
        XCTAssertEqual(preview.state, .failed("Not a ZIP"))

        preview.load("https://h/a.zip", binary: try engine("echo 'text for people'; exit 1"), environment: [:])
        wait(preview)
        XCTAssertEqual(preview.state, .failed("KGet could not read this ZIP."))
    }

    func testLinksInErrorsAreShortened() {
        for (message, shown) in [
            ("HTTP 404 Not Found: http://user:p@ss@h:80/a.zip?token=1#x", "HTTP 404 Not Found: http://h:80/a.zip"),
            ("error sending request for url (https://h/a.zip?sig=a)b)", "error sending request for url (https://h/a.zip)"),
            ("https://u@h?k=1 and https://h/b.zip failed", "https://h and https://h/b.zip failed"),
            ("Not a ZIP archive: no End of Central Directory record", "Not a ZIP archive: no End of Central Directory record"),
        ] {
            XCTAssertEqual(ZipPreview.shortLinks(in: message), shown)
        }
    }

    func testStoppingEndsTheEngineAndIgnoresItsAnswer() throws {
        let pid = folder.appendingPathComponent("pid").path
        let preview = ZipPreview()
        preview.load("https://h/a.zip", binary: try engine("echo $$ > '\(pid)'; exec sleep 30"), environment: ["PATH": "/bin:/usr/bin"])
        let limit = Date().addingTimeInterval(10)
        var id: Int32?
        while id == nil, Date() < limit {
            id = (try? String(contentsOfFile: pid, encoding: .utf8)).flatMap { Int32($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
            RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        }
        let engine = try XCTUnwrap(id)
        preview.cancel()
        while kill(engine, 0) == 0, Date() < limit { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
        XCTAssertNotEqual(kill(engine, 0), 0, "the engine is still running")
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        XCTAssertEqual(preview.state, .idle)
    }
}
