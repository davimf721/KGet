//
//  SharedLink.swift
//  KGet Share Extension
//
//  Turns what another app shares into the kget:// link that opens KGet.
//  No AppKit here, so the SwiftPM tests can check it (KGE-114).
//

import Foundation

enum SharedLink {
    /// The link inside a shared item. `loadItem` hands a URL over as `URL`,
    /// `NSURL`, `Data` (Safari, among others) or a `String`, depending on the
    /// app that shares it; until KGE-114 only `URL` was read, so Share > KGet
    /// from Safari closed without opening anything.
    static func string(from item: Any?) -> String? {
        let text: String?
        switch item {
        case let url as URL:
            text = url.absoluteString
        case let url as NSURL:
            text = url.absoluteString
        case let data as Data:
            text = URL(dataRepresentation: data, relativeTo: nil)?.absoluteString
                ?? String(data: data, encoding: .utf8)
        case let string as String:
            text = string
        case let string as NSAttributedString:
            text = string.string
        default:
            text = nil
        }
        let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }

    /// `kget://download?url=<link>`, which the app opens in its New Download
    /// sheet.
    static func kgetURL(for link: String) -> URL? {
        // .urlQueryAllowed keeps "&", "=", "+" and "?", which would split the
        // original URL into several query items: encode them too.
        var allowed = CharacterSet.urlQueryAllowed
        allowed.remove(charactersIn: "&=+?#")
        guard
            let encoded = link.trimmingCharacters(in: .whitespacesAndNewlines)
                .addingPercentEncoding(withAllowedCharacters: allowed)
        else { return nil }
        return URL(string: "kget://download?url=\(encoded)")
    }

    /// True for HTTP(S), FTP, SFTP, WebDAV and magnet links.
    static func looksLikeDownloadURL(_ s: String) -> Bool {
        let lower = s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return ["http://", "https://", "ftp://", "sftp://", "webdav://", "webdavs://", "magnet:"]
            .contains { lower.hasPrefix($0) }
    }
}
