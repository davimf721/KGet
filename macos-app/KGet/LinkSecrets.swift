//
//  LinkSecrets.swift
//  KGet
//
//  Links whose secret (`?token=...`) is not shown or saved. The engine alone
//  knows which parameters are secrets (src/privacy.rs): it writes *** in their
//  place. Until it gave its form of a link, the app shows none of the query.
//

import SwiftUI

enum LinkSecrets {
    /// `privacy.hide_link_secrets`. Main queue only.
    static var areHidden = true

    static let copyHint = "The link has *** in place of its secret, which KGet does not keep, for your safety: the copy does not download."

    /// For a link that did not go through the engine: without its query.
    static func shown(_ link: String) -> String {
        areHidden ? withoutQuery(link) : UrlPattern.shown(link)
    }

    /// `shown`, whatever the setting says.
    static func withoutQuery(_ link: String) -> String {
        let link = UrlPattern.shown(link)
        guard !link.lowercased().hasPrefix("magnet:"), let query = link.firstIndex(where: { "?#".contains($0) }),
              link[query...].contains("=") else { return link }
        return link[...query] + "…"
    }

    /// The files of a pattern: also what tells one link from another, but
    /// not a value that they all have.
    static func shown(_ link: String, among links: [String]) -> String {
        guard areHidden, let first = links.first, let last = links.last else { return UrlPattern.shown(link) }
        let parts = [link, first, last].map { UrlPattern.shown($0).split(separator: "?", maxSplits: 1).map(String.init) }
        let queries = parts.map { ($0.count > 1 ? $0[1] : "").components(separatedBy: "&") }
        guard parts[0].count > 1, queries.allSatisfy({ $0.count == queries[0].count }) else { return shown(link) }
        let query = queries[0].indices.map { index -> String in
            let pair = queries[0][index]
            guard queries[1][index] == queries[2][index], let equals = pair.firstIndex(of: "=") else { return pair }
            return pair[...equals] + "…"
        }
        return parts[0][0] + "?" + query.joined(separator: "&")
    }

    /// Whether `shown` is `link` with *** in place of its secrets. They may be
    /// after a `#` too, or in a link inside a parameter.
    /// Compared parameter by parameter, in one pass: a regular expression with
    /// several `.+` takes seconds on a link made for it.
    static func matches(_ link: String, shown: String) -> Bool {
        func parameters(_ link: String) -> [String] {
            link.split(omittingEmptySubsequences: false) { "&;".contains($0) }
                .map { String($0).removingPercentEncoding ?? String($0) }
        }
        guard shown.contains("***") else { return false }
        let whole = parameters(link), hidden = parameters(shown)
        return whole.count == hidden.count && zip(whole, hidden).allSatisfy(fits)
    }

    /// `hidden` with something in place of each ***. Taking the first place
    /// where the next piece fits never loses a match, so nothing is retried.
    private static func fits(_ text: String, _ hidden: String) -> Bool {
        let pieces = hidden.components(separatedBy: "***")
        guard pieces.count > 1, let first = pieces.first, let last = pieces.last else { return text == hidden }
        guard text.hasPrefix(first) else { return false }
        var rest = text.dropFirst(first.count)
        for piece in pieces.dropFirst().dropLast() where !rest.isEmpty {
            let secret = rest.dropFirst()
            if piece.isEmpty { rest = secret; continue }
            guard let found = secret.range(of: piece, options: .literal) else { return false }
            rest = rest[found.upperBound...]
        }
        return !rest.isEmpty && rest.dropFirst().hasSuffix(last)
    }
}

extension DownloadManager {
    /// Reads how many saved links lost their secret in a cleaning that the
    /// person was not told about.
    func countCleanedLinks() {
        guard let binary = kgetBinaryPath() else { return }
        let environment = buildEnvironment()
        settingWrites.async { [weak self] in
            let answer = Self.run(binary, ["config", "privacy", "--json"], environment, events: ["privacy"])
            DispatchQueue.main.async { self?.cleanedLinks = Int(answer?.int64("link_secrets_cleaned") ?? 0) }
        }
    }

    /// Calls `clean` if the engine is sure that links saved whole may lose
    /// their secrets, as it does for the history. Removing has no way back:
    /// without a clear answer nothing is called.
    func whenOldLinksMayBeCleaned(_ clean: @escaping () -> Void) {
        guard let binary = kgetBinaryPath() else { return }
        let environment = buildEnvironment()
        settingWrites.async {
            let answer = Self.run(binary, ["config", "privacy", "--json"], environment, events: ["privacy"])
            guard answer?.bool("hide_link_secrets") == true, answer?.bool("setting_sure") == true else { return }
            DispatchQueue.main.async(execute: clean)
        }
    }

    /// The setting was turned on: what the saved list has whole loses its
    /// secrets once the engine is sure. In memory the links stay whole, so
    /// Resume goes on until the app quits.
    func cleanSavedLinks() {
        var rows = downloads
        for index in rows.indices where rows[index].queueJobId == nil && !rows[index].linkSecretRemoved
            && !rows[index].secretCleaned && rows[index].withoutLinkSecret != nil {
            rows[index].keepsWholeLink = true
        }
        let whole = Set(rows.filter(\.keepsWholeLink).map(\.id))
        guard !whole.isEmpty else { return }
        downloads = rows // at once: each change saves the list
        cleanWhenSure(whole)
    }

    /// `rows` have `keepsWholeLink` until then.
    func cleanWhenSure(_ rows: Set<UUID>) {
        whenOldLinksMayBeCleaned { [weak self] in
            // Turned off again while the engine answered.
            guard let self, self.hideLinkSecrets else { return }
            for index in self.downloads.indices where rows.contains(self.downloads[index].id) {
                self.downloads[index].secretCleaned = true
                self.downloads[index].keepsWholeLink = false
            }
        }
    }

    /// Turns the setting on. There is no way back from the cleaning, so it is
    /// on only when the engine saved it.
    func startHidingLinkSecrets() {
        guard let binary = kgetBinaryPath() else {
            settingNotices[.hideSecrets] = SettingNotice(
                message: "Not turned on: kget-bin is missing. Install KGet again.", canRestart: false)
            return
        }
        settingEdits[.hideSecrets, default: 0] += 1 // over a change that still waits
        let edit = settingEdits[.hideSecrets], environment = buildEnvironment()
        isHidingLinkSecrets = true
        settingWrites.async { [weak self] in
            let answer = Self.run(binary, ["config", "set", "--json", "--", SharedSetting.hideSecrets.rawValue, "true"], environment)
            DispatchQueue.main.async {
                self?.isHidingLinkSecrets = false
                guard let self, self.settingEdits[.hideSecrets] == edit else { return }
                guard answer?.event == "config" else {
                    let reason = answer?.string("message") ?? "kget-bin gave no answer."
                    self.settingNotices[.hideSecrets] = SettingNotice(message: "Not turned on: \(reason)", canRestart: false)
                    return
                }
                SharedSetting.hideSecrets.sync = .saved
                self.hideLinkSecrets = true
                self.saveSettings()
                self.settingNotices[.hideSecrets] = Self.notice(for: answer)
                self.loadHistory() // the engine cleaned it
                self.countCleanedLinks()
            }
        }
    }

    /// The person was told about those shown, not about any cleaned since.
    func cleanedLinksSeen() {
        let count = cleanedLinks
        cleanedLinks = 0
        guard count > 0, let binary = kgetBinaryPath() else { return }
        let environment = buildEnvironment()
        settingWrites.async {
            _ = Self.run(binary, ["config", "privacy", "--seen", String(count), "--json"], environment, events: ["privacy"])
        }
    }

    /// Opens New Download with the copied link, or empty.
    func pasteMissingLink() {
        needsLinkFor = nil
        let copied = pasteboard.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if isDownloadableURL(copied) { offerInSheet(copied) } else { showNewDownloadSheet = true }
    }

    var cleanedLinksText: String {
        let links = cleanedLinks == 1 ? "the secret of 1 old link was" : "the secrets of \(cleanedLinks) old links were"
        return "For your safety, \(links) removed from the history (such as a token or a key). To download one of "
            + "those files again, copy its link from the site. You can turn this off for new links in Settings, "
            + "Downloads, Privacy."
    }
}

/// Says that a file needs its link again, and, once, that links were cleaned.
struct LinkNotices: View {
    @EnvironmentObject var downloadManager: DownloadManager

    var body: some View {
        if let name = downloadManager.needsLinkFor {
            notice("“\(name)” cannot be downloaded again from here: for your safety, its link was saved without its "
                + "secret. Copy the link from the site again.") {
                Button("Paste Link") { downloadManager.pasteMissingLink() }
                Button("Dismiss") { downloadManager.needsLinkFor = nil }
            }
        }
        if downloadManager.cleanedLinks > 0 {
            notice(downloadManager.cleanedLinksText) {
                Button("OK") { downloadManager.cleanedLinksSeen() }
            }
        }
    }

    private func notice<Actions: View>(_ text: String, @ViewBuilder actions: () -> Actions) -> some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: "lock.shield.fill").foregroundStyle(Color.accentColor)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 6) {
                Text(text)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) { actions() }
            }
            Spacer(minLength: 0)
        }
        .controlSize(.small)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(Color.accentColor.opacity(0.07))
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
    }
}
