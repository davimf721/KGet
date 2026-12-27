//
//  UrlPattern.swift
//  KGet
//
//  A link that stands for several files, such as file[01-10].zip. kget-bin
//  lists them (`--expand-url --jsonl`, events `url_list` and `error`) without
//  downloading. The patterns were contributed by yehia2amer (#14).
//

import SwiftUI

enum UrlPattern: Equatable {
    /// An ordinary link.
    case none
    case checking
    case links([String])
    /// A pattern of a single file, such as f[1-1].zip: an ordinary download
    /// of this link.
    case one(String)
    case invalid(String)

    /// Whether to ask kget. It alone decides what is a pattern: this only
    /// leaves out ordinary links, also those with an IPv6 address or `x[]=`.
    static func isLikely(_ link: String) -> Bool {
        !link.lowercased().hasPrefix("magnet:")
            && link.range(of: #"\[[^\[\]]*[^\[\]:]-[^\[\]]+\]|\{[^{}]*,[^{}]*\}"#, options: .regularExpression) != nil
    }

    /// Splits off the user and password: other programs on this Mac can read
    /// the arguments of a process.
    static func splitLogin(_ link: String) -> (link: String, login: String) {
        guard let scheme = link.range(of: "://") else { return (link, "") }
        let rest = link[scheme.upperBound...]
        let end = rest.firstIndex { "/?#".contains($0) } ?? rest.endIndex
        guard let at = rest[..<end].lastIndex(of: "@") else { return (link, "") }
        return (String(link[..<scheme.upperBound]) + String(rest[rest.index(after: at)...]), String(rest[...at]))
    }

    /// Whether the password has a "/", "?" or "#" not encoded. The link then
    /// ends its server there, and what follows the ":" is not a port.
    static func hasBrokenLogin(_ link: String) -> Bool {
        guard !link.lowercased().hasPrefix("magnet:"), splitLogin(link).login.isEmpty,
              let scheme = link.range(of: "://") else { return false }
        let rest = link[scheme.upperBound...]
        let end = rest.firstIndex { "/?#".contains($0) } ?? rest.endIndex
        guard rest[end...].contains("@"), !rest[..<end].hasSuffix(":") else { return rest[end...].contains("@") }
        // Without IPv6 addresses and patterns, which have a ":" of their own.
        let server = rest[..<end].replacingOccurrences(of: #"\[[^\[\]]*\]|\{[^{}]*\}"#, with: "", options: .regularExpression)
        guard let colon = server.firstIndex(of: ":") else { return false }
        return !server[server.index(after: colon)...].allSatisfy { ("0"..."9").contains($0) }
    }

    static func result(of event: KEvent?, for bare: String, login: String) -> UrlPattern {
        guard let event else { return .invalid("KGet could not read this pattern.") }
        if event.event == "url_list", let links = event.raw["urls"] as? [String] {
            // A link without a pattern comes back as it was sent.
            if links.isEmpty || links == [bare] { return .none }
            let whole = links.map { link in
                guard let scheme = link.range(of: "://") else { return link }
                return String(link[..<scheme.upperBound]) + login + String(link[scheme.upperBound...])
            }
            return whole.count == 1 ? .one(whole[0]) : .links(whole)
        }
        return .invalid(event.string("message") ?? "KGet could not read this pattern.")
    }

    /// Without the user and password, for the screen and for copying.
    static func shown(_ link: String) -> String {
        guard hasBrokenLogin(link), let scheme = link.range(of: "://"), let at = link.lastIndex(of: "@") else {
            return splitLogin(link).link
        }
        return String(link[..<scheme.upperBound]) + String(link[link.index(after: at)...])
    }
}

extension DownloadManager {
    /// What `link` stands for.
    func expand(_ link: String) async -> UrlPattern {
        guard UrlPattern.isLikely(link) else { return .none }
        // It would go whole to the arguments of the process.
        guard !UrlPattern.hasBrokenLogin(link) else {
            return .invalid("This link is not valid. In a password, write “/” as %2F, “?” as %3F and “#” as %23.")
        }
        guard let binary = kgetBinaryPath() else {
            return .invalid("KGet's download engine (kget-bin) was not found. Install KGet again.")
        }
        let (bare, login) = UrlPattern.splitLogin(DownloadValidator.normalize(link))
        let environment = buildEnvironment()
        return await withCheckedContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async {
                let event = Self.run(binary, ["--expand-url", "--jsonl", "--", bare], environment, events: ["url_list", "error"])
                done.resume(returning: UrlPattern.result(of: event, for: bare, login: login))
            }
        }
    }

    /// Why the queue cannot take the files of a pattern. Up to 10,000 of them
    /// must not run in the app, which starts a process for each.
    func patternProblem(folder: String) -> String? {
        switch queueState {
        case .connected:
            guard let root = queue.folder, !Self.isInside(folder, root) else { return nil }
            return "Several files need the download queue, which saves only in “\(root)”."
        case .connecting: return nil
        default: return "Several files need the download queue, which is not running. Start it in the main window."
        }
    }

    /// Adds the files of a pattern to the queue, the first one first.
    @discardableResult
    func startDownloads(_ links: [String], outputPath: String, advanced: Bool) -> Bool {
        if let problem = patternProblem(folder: outputPath) {
            lastStartError = problem
            return false
        }
        if let problem = links.lazy.compactMap(DownloadValidator.validate).first {
            lastStartError = problem
            return false
        }
        let active = Set(downloads.filter { [.pending, .downloading, .verifying, .extracting, .paused].contains($0.status) }
            .map { UrlPattern.shown($0.wholeURL ?? $0.url) })
        let new = links.filter { !active.contains(UrlPattern.shown($0)) }
        guard !new.isEmpty else {
            lastStartError = "These downloads are already in the list."
            return false
        }
        lastStartError = nil
        let rows = new.map { createDownload(url: $0, outputPath: outputPath, advanced: advanced) }
        DispatchQueue.main.async {
            self.downloads.insert(contentsOf: rows.reversed(), at: 0)
            self.selectedDownloadId = rows.first?.id
            self.submit(rows, onlyInQueue: true)
        }
        return true
    }

    /// Starts a link typed or pasted in the app. One with a pattern goes to
    /// the New Download sheet, which lists its files first.
    @discardableResult
    func startOrList(_ link: String, advanced: Bool? = nil) -> Bool {
        guard UrlPattern.isLikely(link), DownloadValidator.validate(link) == nil else {
            return startDownload(url: link, advanced: advanced)
        }
        offerInSheet(DownloadValidator.normalize(link))
        return true
    }
}

// MARK: - Views

/// The row of the New Download sheet.
struct UrlPatternRow: View {
    let pattern: UrlPattern
    @Binding var isOn: Bool
    @State private var showsLinks = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            GlassRow(icon: "square.stack.3d.down.right.fill", iconColor: .teal, title: "Link with a pattern", subtitle: subtitle) {
                if case .links = pattern { Button("Show List…") { showsLinks = true } }
                if pattern == .checking { ProgressView().controlSize(.small).accessibilityLabel("Reading the pattern") }
                Toggle("Download every file of the pattern", isOn: $isOn).labelsHidden()
            }
            if case .invalid(let message) = pattern {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14).padding(.bottom, 10)
            }
        }
        .controlSize(.small)
        .sheet(isPresented: $showsLinks) {
            if case .links(let links) = pattern { UrlPatternList(links: links) }
        }
    }

    private var subtitle: String {
        if !isOn { return "Off: downloads the link exactly as written" }
        if case .links(let links) = pattern { return "Stands for \(links.count.formatted()) files" }
        if case .one(let link) = pattern { return "Stands for one file: \(LinkSecrets.shown(link))" }
        return "Such as file[01-10].zip or {a,b}.zip"
    }
}

struct UrlPatternList: View {
    let links: [String]
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("\(links.count.formatted()) files").font(.headline)
            List(links.indices, id: \.self) { index in
                let link = LinkSecrets.shown(links[index], among: links)
                Text(link).font(.system(size: 12)).lineLimit(1).truncationMode(.middle).help(link)
            }
            HStack {
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 520, height: 420)
    }
}
