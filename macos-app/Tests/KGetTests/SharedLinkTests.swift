import XCTest
@testable import KGetShareLink

/// Share > KGet: the shared item may come in several forms (KGE-114).
final class SharedLinkTests: KGetTestCase {
    private let link = "https://example.com/files/a.iso?x=1&y=2"

    func testEveryFormOfASharedURLGivesTheLink() throws {
        let url = try XCTUnwrap(URL(string: link))
        let forms: [Any] = [
            url,
            url as NSURL,
            url.dataRepresentation,           // Safari hands public.url over as Data
            Data(link.utf8),
            link,
            "  \(link)\n",
            NSAttributedString(string: link),
        ]
        for item in forms {
            XCTAssertEqual(SharedLink.string(from: item), link, "\(type(of: item))")
        }
    }

    func testNothingUsableGivesNil() {
        for item: Any? in [nil, "", "   ", Data(), 42] {
            XCTAssertNil(SharedLink.string(from: item), "\(String(describing: item))")
        }
    }

    func testTheKGetLinkKeepsTheWholeURLInOneQueryItem() throws {
        let kget = try XCTUnwrap(SharedLink.kgetURL(for: link))
        XCTAssertEqual(kget.scheme, "kget")
        XCTAssertEqual(kget.host, "download")
        let items = URLComponents(url: kget, resolvingAgainstBaseURL: false)?.queryItems
        XCTAssertEqual(items?.count, 1)
        XCTAssertEqual(items?.first?.name, "url")
        XCTAssertEqual(items?.first?.value, link)
    }

    func testOnlyDownloadLinksAreSent() {
        for ok in ["https://a.b/c", "HTTP://a.b", "ftp://h/f", "sftp://h/f", "webdavs://h/f", "magnet:?xt=urn:btih:abc"] {
            XCTAssertTrue(SharedLink.looksLikeDownloadURL(ok), ok)
        }
        for bad in ["file:///etc/hosts", "javascript:alert(1)", "kget://download?url=x", "just text"] {
            XCTAssertFalse(SharedLink.looksLikeDownloadURL(bad), bad)
        }
    }
}
