import XCTest
@testable import KGet

/// A link from outside the app (any web page can open a kget:// link) only
/// fills in the New Download sheet, and nothing in a link is ever read as an
/// option of kget-bin (KGE-108).
final class LinkSafetyTests: XCTestCase {
    private var manager: DownloadManager!

    override func setUp() {
        // Any kget-bin these tests start inherits this, so it can never write
        // to the real history.db or config.json.
        setenv("KGET_CONFIG_DIR", FileManager.default.temporaryDirectory
            .appendingPathComponent("kget-tests-\(UUID().uuidString)").path, 1)
        manager = DownloadManager()
        // UNUserNotificationCenter aborts outside an app bundle.
        manager.showNotifications = false
        // A run of kget-bin here would be a bug: fail loudly.
        manager.kgetBinaryPath = { "/nonexistent/kget-bin-must-not-run" }
    }

    private func download(_ url: String) -> Download {
        Download(id: UUID(), url: url, outputPath: "/tmp",
                 fullFilePath: "/tmp/file.bin", status: .pending, progress: 0,
                 speed: "", eta: "", isTorrent: false)
    }

    func testTextStartingWithADashIsRefused() {
        for text in ["--help", "-O/etc/x", "--version.torrent", "  -a https://example.com/x"] {
            XCTAssertNotNil(DownloadValidator.validate(DownloadValidator.normalize(text)), text)
        }
        XCTAssertNil(DownloadValidator.validate("https://example.com/a-b.iso"))
        XCTAssertNil(DownloadValidator.validate("/Users/me/Downloads/x.torrent"))
    }

    func testTheLinkComesLastAfterTheEndOfOptions() {
        let args = manager.buildArguments(for: download("https://example.com/x.iso"), advanced: true,
                                          extraArgs: ["-c"])
        XCTAssertEqual(Array(args.suffix(2)), ["--", "https://example.com/x.iso"])
        XCTAssertEqual(args.filter { $0 == "--" }.count, 1)
        let end = args.firstIndex(of: "--")!
        XCTAssertTrue(args[..<end].contains("-c"), "resume flag must stay an option")
        XCTAssertTrue(args[..<end].contains("--jsonl"))

        // The yt-dlp route too.
        let video = manager.buildArguments(for: download("https://www.youtube.com/watch?v=abc"), advanced: false)
        XCTAssertEqual(Array(video.suffix(2)), ["--", "https://www.youtube.com/watch?v=abc"])
        XCTAssertTrue(video.contains("--ytdlp"))
    }

    func testLinkTextOfEachKindOfLink() {
        func text(_ s: String) -> String? { DownloadManager.linkText(from: URL(string: s)!) }
        XCTAssertEqual(text("kget://download?url=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1%26c%3D2"),
                       "https://example.com/a?b=1&c=2")
        XCTAssertEqual(text("kget://example.com/file.iso"), "https://example.com/file.iso")
        XCTAssertEqual(text("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567"),
                       "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567")
        XCTAssertEqual(DownloadManager.linkText(from: URL(fileURLWithPath: "/tmp/a.torrent")), "/tmp/a.torrent")
        XCTAssertNil(text("https://example.com/x"))
        // An option smuggled through a link is only text; the sheet refuses it.
        let smuggled = text("kget://download?url=--output%3D%2Fetc%2Fx.torrent")
        XCTAssertEqual(smuggled, "--output=/etc/x.torrent")
        XCTAssertNotNil(DownloadValidator.validate(smuggled!))
    }

    func testALinkFromOutsideOnlyFillsTheSheet() {
        manager.offerLink(URL(string: "kget://download?url=https%3A%2F%2Fexample.com%2Fx.iso")!)
        XCTAssertEqual(manager.incomingLink, "https://example.com/x.iso")
        XCTAssertTrue(manager.showNewDownloadSheet)
        XCTAssertTrue(manager.downloads.isEmpty, "a link must not start a download")

        manager.offerLink(URL(string: "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567")!)
        XCTAssertTrue(manager.downloads.isEmpty)

        // Links the app does not handle change nothing.
        manager.incomingLink = nil
        manager.offerLink(URL(string: "https://example.com/x")!)
        XCTAssertNil(manager.incomingLink)
    }
}
