//
//  SettingsView.swift
//  KGet
//
//  Settings — liquid glass sections + About page redesign
//

import SwiftUI

// MARK: - Settings View

struct SettingsView: View {
    @EnvironmentObject var downloadManager: DownloadManager
    @EnvironmentObject var updates: UpdateManager
    @State private var downloadPath: String = ""
    @State private var showNotifications: Bool = true
    @State private var speedLimit: String = ""
    @State private var useAdvancedByDefault: Bool = false
    @State private var verifyISOIntegrity: Bool = true
    @State private var autoExtract: Bool = false
    @State private var autoReferer = true
    @State private var asksToClean = false
    @State private var videoQuality: String = "best"
    @State private var ytdlpPath: String = ""
    private let videoQualities = ["best", "1080p", "720p", "480p", "360p", "audio"]

    var body: some View {
        TabView {
            generalTab
                .tabItem { Label("General", systemImage: "gear") }

            downloadsTab
                .tabItem { Label("Downloads", systemImage: "arrow.down.circle") }

            aboutTab
                .tabItem { Label("About", systemImage: "info.circle") }
        }
        .frame(width: 540, height: 500)
        .onAppear {
            downloadPath    = downloadManager.defaultDownloadPath.path
            verifyISOIntegrity  = downloadManager.verifyISOIntegrity
            showNotifications   = downloadManager.showNotifications
            useAdvancedByDefault = downloadManager.useAdvancedByDefault
            speedLimit          = downloadManager.speedLimitKBPerSecond
            autoExtract         = downloadManager.autoExtract
            videoQuality        = downloadManager.videoQuality
            ytdlpPath           = downloadManager.ytdlpPath
            autoReferer         = downloadManager.autoReferer
            downloadManager.syncSharedSettings()
        }
        // Changed by another program (`kget config set`).
        .onChange(of: downloadManager.speedLimitKBPerSecond) { v in speedLimit = v }
        .onChange(of: downloadManager.ytdlpPath)             { v in ytdlpPath = v }
        .onChange(of: downloadManager.autoReferer)           { v in autoReferer = v }
        .onChange(of: verifyISOIntegrity)   { v in downloadManager.verifyISOIntegrity = v;      downloadManager.saveSettings() }
        .onChange(of: showNotifications)    { v in downloadManager.showNotifications = v;        downloadManager.saveSettings() }
        .onChange(of: useAdvancedByDefault) { v in downloadManager.useAdvancedByDefault = v;    downloadManager.saveSettings() }
        .onChange(of: speedLimit) { v in
            guard v != downloadManager.speedLimitKBPerSecond else { return }
            downloadManager.speedLimitKBPerSecond = v
            downloadManager.sharedSettingChanged(.limit)
        }
        .onChange(of: autoExtract)          { v in downloadManager.autoExtract = v;             downloadManager.saveSettings() }
        .onChange(of: videoQuality)         { v in downloadManager.videoQuality = v;            downloadManager.saveSettings() }
        .onChange(of: ytdlpPath) { v in
            guard v != downloadManager.ytdlpPath else { return }
            downloadManager.ytdlpPath = v
            downloadManager.sharedSettingChanged(.ytdlp)
        }
        .onChange(of: autoReferer) { v in
            guard v != downloadManager.autoReferer else { return }
            downloadManager.autoReferer = v
            downloadManager.sharedSettingChanged(.referer)
        }
    }

    private func showSecrets() {
        downloadManager.hideLinkSecrets = false
        downloadManager.sharedSettingChanged(.hideSecrets)
    }

    // MARK: - General Tab

    private var generalTab: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {

                // Download Location section
                GlassSection(header: "Storage") {
                    GlassRow(icon: "folder.fill", iconColor: .blue, title: "Download Location") {
                        HStack(spacing: 8) {
                            Text(downloadPath)
                                .font(.system(size: 12))
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .frame(maxWidth: 200, alignment: .trailing)
                                .help(downloadPath)
                            Button("Choose…") { selectDownloadFolder() }
                                .buttonStyle(.bordered)
                                .controlSize(.small)
                        }
                    }
                    SettingNoticeRow(notice: downloadManager.folderNotice, isFolder: true)
                }

                GlassSection(header: "Download Queue") {
                    GlassRow(
                        icon: "tray.full.fill",
                        iconColor: .green,
                        title: downloadManager.queueStatus,
                        subtitle: downloadManager.queueDetails ?? "Downloads go on in it while KGet is closed"
                    ) {
                        QueueServiceButton().controlSize(.small)
                    }
                }

                // Notifications section
                GlassSection(header: "Notifications") {
                    GlassRow(
                        icon: "bell.badge.fill",
                        iconColor: .red,
                        title: "Show on completion",
                        subtitle: "Get a notification when each download finishes"
                    ) {
                        Toggle("", isOn: $showNotifications).labelsHidden()
                    }
                }

                GlassSection(header: "Updates") {
                    GlassRow(
                        icon: "arrow.down.app.fill",
                        iconColor: .accentColor,
                        title: "Check for updates automatically",
                        subtitle: "Once a day, when KGet opens. Nothing is installed without asking"
                    ) {
                        Toggle("Check for updates automatically", isOn: $updates.checksAutomatically).labelsHidden()
                    }
                }

                Spacer()
            }
            .padding(20)
        }
    }

    // MARK: - Downloads Tab

    private var downloadsTab: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {

                // Performance section
                GlassSection(header: "Performance") {
                    GlassRow(
                        icon: "bolt.fill",
                        iconColor: .orange,
                        title: "Turbo mode by default",
                        subtitle: "Download files in parallel chunks for maximum speed"
                    ) {
                        Toggle("", isOn: $useAdvancedByDefault).labelsHidden()
                    }

                    GlassDivider()

                    GlassRow(icon: "speedometer", iconColor: .purple, title: "Speed limit (KB/s)",
                             subtitle: "The downloads in the queue share this limit") {
                        TextField("0 = unlimited", text: $speedLimit)
                            .textFieldStyle(.roundedBorder)
                            .frame(width: 110)
                            .font(.system(size: 12, design: .monospaced))
                    }
                    SettingNoticeRow(notice: downloadManager.settingNotices[.limit])
                }

                // Privacy section
                GlassSection(header: "Privacy") {
                    GlassRow(
                        icon: "hand.raised.fill",
                        iconColor: .blue,
                        title: "Send Referer automatically",
                        subtitle: "Gives servers the address of their own site; some mirrors refuse downloads without it"
                    ) {
                        Toggle("Send Referer automatically", isOn: $autoReferer).labelsHidden()
                    }
                    SettingNoticeRow(notice: downloadManager.settingNotices[.referer])
                    GlassRow(
                        icon: "lock.shield.fill",
                        iconColor: .green,
                        title: "Hide secrets in links",
                        subtitle: "Shows and saves *** in place of a token, key or password in a link. The cost: such a "
                            + "file cannot be downloaded again from the history; you copy its link from the site again. "
                            + "Turning it off does not bring back old links."
                    ) {
                        Toggle("Hide secrets in links", isOn: Binding(
                            get: { downloadManager.hideLinkSecrets },
                            // There is no way back from the cleaning.
                            set: { if $0 { asksToClean = true } else { showSecrets() } }
                        )).labelsHidden().disabled(downloadManager.isHidingLinkSecrets)
                    }
                    .alert("Hide secrets in links?", isPresented: $asksToClean) {
                        Button("Hide and Clean", role: .destructive) { downloadManager.startHidingLinkSecrets() }
                        Button("Cancel", role: .cancel) {}
                    } message: {
                        Text("This also removes the secrets from the links already in the history and in the list of "
                            + "unfinished downloads, now. It cannot be undone: to download one of those files again, "
                            + "you need its link from the site.")
                    }
                    SettingNoticeRow(notice: downloadManager.settingNotices[.hideSecrets])
                }

                // Video section
                GlassSection(header: "Video Downloads (yt-dlp)") {
                    GlassRow(icon: "play.rectangle.fill", iconColor: .red, title: "Default quality",
                             subtitle: "Used when yt-dlp downloads YouTube, Vimeo, etc.") {
                        Picker("", selection: $videoQuality) {
                            Text("Best available").tag("best")
                            Text("1080p").tag("1080p")
                            Text("720p").tag("720p")
                            Text("480p").tag("480p")
                            Text("360p").tag("360p")
                            Text("Audio only").tag("audio")
                        }
                        .labelsHidden()
                        .frame(width: 140)
                        .pickerStyle(.menu)
                    }
                    GlassRow(icon: "terminal.fill", iconColor: .gray, title: "yt-dlp path",
                             subtitle: "Leave empty to auto-detect (Homebrew, MacPorts, pipx)") {
                        HStack {
                            TextField("/opt/homebrew/bin/yt-dlp", text: $ytdlpPath)
                                .textFieldStyle(.roundedBorder)
                                .frame(width: 170)
                                .help(ytdlpPath)
                            Button("Choose…") {
                                let panel = NSOpenPanel()
                                panel.canChooseFiles = true
                                panel.canChooseDirectories = false
                                panel.allowsMultipleSelection = false
                                if panel.runModal() == .OK, let url = panel.url { ytdlpPath = url.path }
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                    }
                    SettingNoticeRow(notice: downloadManager.settingNotices[.ytdlp])
                }

                GlassSection(header: "After Download") {
                    GlassRow(
                        icon: "archivebox.fill",
                        iconColor: .indigo,
                        title: "Auto-extract archives",
                        subtitle: "Unzip/untar .zip, .tar.gz, .7z files after download"
                    ) {
                        Toggle("", isOn: $autoExtract).labelsHidden()
                    }

                    GlassDivider()

                    GlassRow(
                        icon: "checkmark.shield.fill",
                        iconColor: .green,
                        title: "Auto-verify ISO files",
                        subtitle: "Calculate SHA256 checksum after downloading .iso files"
                    ) {
                        Toggle("", isOn: $verifyISOIntegrity).labelsHidden()
                    }
                }

                // Diagnostics section
                GlassSection(header: "Diagnostics") {
                    GlassRow(icon: "stethoscope", iconColor: .teal, title: "Environment check",
                             subtitle: "Runs kget --doctor: paths, yt-dlp, tools, features") {
                        Button("Run") { downloadManager.runDiagnostics() }
                    }
                    if !downloadManager.diagnostics.isEmpty {
                        ScrollView {
                            Text(downloadManager.diagnostics)
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .frame(height: 140)
                        .padding(.horizontal, 12)
                        .padding(.bottom, 8)
                    }
                }

                Spacer()
            }
            .padding(20)
        }
    }

    // MARK: - About Tab

    private var aboutTab: some View {
        ZStack {
            // Gradient backdrop
            LinearGradient(
                colors: [
                    Color.accentColor.opacity(0.06),
                    Color.purple.opacity(0.04),
                    Color.clear
                ],
                startPoint: .topLeading, endPoint: .bottomTrailing
            )
            .ignoresSafeArea()

            ScrollView { VStack(spacing: 0) {
                Spacer(minLength: 18)

                // Floating glass icon
                ZStack {
                    // Outer glass disc
                    Circle()
                        .fill(.ultraThinMaterial)
                        .overlay {
                            Circle().fill(LinearGradient(
                                colors: [.white.opacity(0.22), .white.opacity(0.02)],
                                startPoint: .topLeading, endPoint: .bottomTrailing
                            ))
                            Circle().strokeBorder(
                                LinearGradient(
                                    colors: [.white.opacity(0.48), .white.opacity(0.08)],
                                    startPoint: .topLeading, endPoint: .bottomTrailing
                                ),
                                lineWidth: 0.75
                            )
                        }
                        .frame(width: 90, height: 90)
                        .shadow(color: Color.accentColor.opacity(0.15), radius: 18, y: 6)
                        .shadow(color: .black.opacity(0.12), radius: 6, y: 3)

                    LogoView().frame(width: 62, height: 62)
                }

                Spacer(minLength: 14)

                // App name + version
                VStack(spacing: 6) {
                    Text("KGet")
                        .font(.system(size: 24, weight: .bold))

                    // Version badge
                    let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "?"
                    Text("Version \(version)")
                        .font(.system(size: 12, weight: .medium))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 4)
                        .background(.secondary.opacity(0.10))
                        .clipShape(Capsule())
                        .overlay { Capsule().strokeBorder(Color.secondary.opacity(0.20), lineWidth: 0.5) }
                }

                Spacer(minLength: 8)

                VStack(spacing: 6) {
                    if let text = updates.noticeText {
                        Text(text).font(.caption).multilineTextAlignment(.center)
                    }
                    HStack(spacing: 8) { UpdateActions(offersLater: false) }.controlSize(.small)
                }
                .padding(.horizontal, 30)

                Spacer(minLength: 8)

                Text("A fast, modern download manager built with Rust and SwiftUI")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 30)

                Spacer(minLength: 14)

                // Glass link buttons
                VStack(spacing: 7) {
                    aboutLink(label: "GitHub Repository",  icon: "chevron.left.forwardslash.chevron.right", dest: "https://github.com/davimf721/KGet",        color: .primary)
                    aboutLink(label: "Report an Issue",    icon: "exclamationmark.bubble",                   dest: "https://github.com/davimf721/KGet/issues", color: .orange)
                    aboutLink(label: "crates.io",          icon: "shippingbox.fill",                         dest: "https://crates.io/crates/Kget",            color: .accentColor)
                }
                .padding(.horizontal, 30)

                Spacer(minLength: 12)

                Text("© 2026 Davi Moreira Fuzatto")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)

                Spacer(minLength: 10)
            } }
        }
    }

    @ViewBuilder
    private func aboutLink(label: String, icon: String, dest: String, color: Color) -> some View {
        if let url = URL(string: dest) {
            Link(destination: url) {
                HStack(spacing: 10) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 7)
                            .fill(color.opacity(0.12))
                            .frame(width: 28, height: 28)
                        Image(systemName: icon)
                            .font(.system(size: 13, weight: .medium))
                            .foregroundStyle(color)
                    }
                    Text(label)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(.primary)
                    Spacer()
                    Image(systemName: "arrow.up.right")
                        .font(.system(size: 11))
                        .foregroundStyle(.tertiary)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
                .background {
                    ZStack {
                        RoundedRectangle(cornerRadius: 10).fill(.ultraThinMaterial)
                        RoundedRectangle(cornerRadius: 10)
                            .fill(LinearGradient(colors: [.white.opacity(0.10), .white.opacity(0.02)], startPoint: .topLeading, endPoint: .bottomTrailing))
                    }
                }
                .overlay {
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(
                            LinearGradient(colors: [.white.opacity(0.30), .white.opacity(0.07)], startPoint: .topLeading, endPoint: .bottomTrailing),
                            lineWidth: 0.75
                        )
                }
                .shadow(color: .black.opacity(0.05), radius: 4, y: 2)
            }
            .buttonStyle(.plain)
        }
    }

    // MARK: - Helpers

    private func selectDownloadFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Select"
        if panel.runModal() == .OK, let url = panel.url {
            downloadPath = url.path
            downloadManager.defaultDownloadPath = url
            downloadManager.sharedSettingChanged(.folder)
        }
    }
}

/// Under a setting the download queue does not use yet.
struct SettingNoticeRow: View {
    @EnvironmentObject var downloadManager: DownloadManager
    let notice: SettingNotice?
    var isFolder = false

    var body: some View {
        if let notice {
            HStack(spacing: 10) {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                    .accessibilityHidden(true)
                Text(notice.message)
                    .font(.caption)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                if notice.canRestart {
                    RestartQueueButton(useFolder: isFolder)
                }
            }
            .controlSize(.small)
            .padding(.horizontal, 14).padding(.bottom, 11)
        }
    }
}

// MARK: - Glass Section

struct GlassSection<Content: View>: View {
    let header: String
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(header.uppercased())
                .font(.system(size: 10, weight: .semibold))
                .tracking(0.5)
                .foregroundStyle(.secondary)
                .padding(.leading, 4)

            VStack(spacing: 0) {
                content
            }
            .background {
                ZStack {
                    RoundedRectangle(cornerRadius: 12).fill(.ultraThinMaterial)
                    RoundedRectangle(cornerRadius: 12)
                        .fill(LinearGradient(colors: [.white.opacity(0.10), .white.opacity(0.02)], startPoint: .topLeading, endPoint: .bottomTrailing))
                }
            }
            .overlay {
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(
                        LinearGradient(colors: [.white.opacity(0.32), .white.opacity(0.07)], startPoint: .topLeading, endPoint: .bottomTrailing),
                        lineWidth: 0.75
                    )
            }
            .shadow(color: .black.opacity(0.06), radius: 6, y: 2)
        }
    }
}

// MARK: - Glass Row

struct GlassRow<Trailing: View>: View {
    let icon: String
    let iconColor: Color
    let title: String
    var subtitle: String? = nil
    @ViewBuilder let trailing: Trailing

    var body: some View {
        HStack(spacing: 12) {
            // Icon chip
            ZStack {
                RoundedRectangle(cornerRadius: 7)
                    .fill(iconColor.opacity(0.15))
                    .frame(width: 32, height: 32)
                    .overlay {
                        RoundedRectangle(cornerRadius: 7)
                            .fill(LinearGradient(colors: [.white.opacity(0.18), .white.opacity(0.02)], startPoint: .topLeading, endPoint: .bottomTrailing))
                    }
                    .overlay {
                        RoundedRectangle(cornerRadius: 7)
                            .strokeBorder(iconColor.opacity(0.20), lineWidth: 0.5)
                    }
                Image(systemName: icon)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(iconColor)
            }

            // Labels
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                if let sub = subtitle {
                    Text(sub)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer()
            // Before the labels, which can wrap; a button would be cut.
            trailing.layoutPriority(1)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}

// MARK: - Glass Divider

struct GlassDivider: View {
    var body: some View {
        Divider()
            .padding(.leading, 58)
            .opacity(0.4)
    }
}

// MARK: - New Download Sheet

struct NewDownloadSheet: View {
    @EnvironmentObject var downloadManager: DownloadManager
    @Environment(\.dismiss) var dismiss

    @State private var url = ""
    @State private var outputPath = ""
    @State private var useAdvancedMode = false
    @State private var verifyChecksum = false
    @State private var expectedSHA256 = ""
    @State private var validationError: String?
    @State private var answer = UrlPattern.none
    @State private var answeredLink = ""
    @State private var usesPattern = true

    /// Never the answer for an earlier link.
    private var pattern: UrlPattern {
        guard usesPattern, UrlPattern.isLikely(url) else { return .none }
        return answeredLink == url ? answer : .checking
    }
    private var patternLinks: [String]? {
        if case .links(let links) = pattern { return links }
        return nil
    }
    private var canStart: Bool {
        guard !url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        if case .invalid = pattern { return false }
        return pattern != .checking && !(patternLinks != nil && patternProblem != nil)
    }
    private var patternProblem: String? {
        patternLinks == nil ? nil : downloadManager.patternProblem(folder: outputPath)
    }

    /// The one file to download, if the link does not stand for several.
    private var singleLink: String {
        if case .one(let link) = pattern { return link }
        return url
    }
    var isISO: Bool { patternLinks == nil && singleLink.lowercased().hasSuffix(".iso") }

    var body: some View {
        VStack(spacing: 20) {
            // Header
            HStack(spacing: 12) {
                ZStack {
                    RoundedRectangle(cornerRadius: 9)
                        .fill(.ultraThinMaterial)
                        .overlay {
                            RoundedRectangle(cornerRadius: 9)
                                .fill(LinearGradient(colors: [.white.opacity(0.18), .white.opacity(0.03)], startPoint: .topLeading, endPoint: .bottomTrailing))
                        }
                        .overlay {
                            RoundedRectangle(cornerRadius: 9)
                                .strokeBorder(LinearGradient(colors: [.white.opacity(0.38), .white.opacity(0.08)], startPoint: .topLeading, endPoint: .bottomTrailing), lineWidth: 0.75)
                        }
                        .frame(width: 34, height: 34)
                    LogoView().frame(width: 24, height: 24)
                }
                Text("New Download")
                    .font(.headline)
                Spacer()
            }

            // Fields
            VStack(spacing: 12) {
                GlassSection(header: "URL") {
                    HStack(spacing: 10) {
                        Image(systemName: "link").foregroundStyle(Color.accentColor).font(.system(size: 14))
                        TextField("https://…", text: $url).textFieldStyle(.plain).font(.system(size: 13))
                    }
                    .padding(.horizontal, 14).padding(.vertical, 10)

                    if UrlPattern.isLikely(url) {
                        GlassDivider()
                        UrlPatternRow(pattern: pattern, isOn: $usesPattern)
                    }
                }

                GlassSection(header: "Save to") {
                    HStack(spacing: 10) {
                        Image(systemName: "folder").foregroundStyle(Color.orange).font(.system(size: 14))
                        Text(outputPath).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Button("Browse…") { selectOutputPath() }.buttonStyle(.bordered).controlSize(.small)
                    }
                    .padding(.horizontal, 14).padding(.vertical, 10)
                }

                GlassSection(header: "Options") {
                    GlassRow(icon: "bolt.fill", iconColor: .orange, title: "Turbo mode",
                             subtitle: "Download in parallel chunks") {
                        Toggle("", isOn: $useAdvancedMode).labelsHidden()
                    }

                    if ZipPreview.isAvailable(for: url) {
                        GlassDivider()
                        ZipPreviewRow(link: url)
                    }

                    if isISO {
                        GlassDivider()
                        GlassRow(icon: "checkmark.shield.fill", iconColor: .green, title: "Verify checksum") {
                            Toggle("", isOn: $verifyChecksum).labelsHidden()
                        }
                        if verifyChecksum {
                            GlassDivider()
                            HStack(spacing: 10) {
                                Image(systemName: "number").foregroundStyle(Color.purple).font(.system(size: 14))
                                TextField("Expected SHA256 (optional)", text: $expectedSHA256)
                                    .textFieldStyle(.plain).font(.system(size: 12, design: .monospaced))
                            }
                            .padding(.horizontal, 14).padding(.vertical, 10)
                        }
                    }
                }
            }

            if let err = patternProblem ?? validationError ?? downloadManager.lastStartError {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                    Text(err)
                }
                .font(.caption).foregroundStyle(.red)
            }

            // Buttons
            HStack {
                Button("Cancel") { dismiss() }
                    .keyboardShortcut(.escape)
                    .buttonStyle(GlassButtonStyle())
                Spacer()
                Button(patternLinks.map { "Download \($0.count.formatted()) Files" } ?? "Download") { startDownload() }
                    .keyboardShortcut(.return)
                    .buttonStyle(.borderedProminent)
                    .disabled(!canStart)
            }
        }
        .padding(20)
        .frame(width: 460)
        .onAppear {
            outputPath   = downloadManager.defaultDownloadPath.path
            verifyChecksum = downloadManager.verifyISOIntegrity
            useAdvancedMode = downloadManager.useAdvancedByDefault
            if let link = downloadManager.incomingLink {
                url = link
                downloadManager.incomingLink = nil
            } else if let clip = NSPasteboard.general.string(forType: .string),
               clip.hasPrefix("http") || clip.hasPrefix("magnet:") || clip.hasPrefix("ftp:") {
                url = clip
            }
        }
        .task(id: PatternQuery(link: url, isOn: usesPattern)) {
            guard pattern == .checking else { return }
            // Until the person stops typing.
            guard (try? await Task.sleep(nanoseconds: 300_000_000)) != nil else { return }
            let link = url, result = await downloadManager.expand(link)
            guard !Task.isCancelled else { return }
            answer = result
            answeredLink = link
        }
        // Another link while the sheet is open replaces the one shown.
        .onChange(of: downloadManager.incomingLink) { link in
            guard let link else { return }
            url = link
            validationError = nil
            downloadManager.incomingLink = nil
        }
    }

    private func selectOutputPath() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Select"
        if panel.runModal() == .OK, let u = panel.url { outputPath = u.path }
    }

    private struct PatternQuery: Equatable {
        let link: String
        let isOn: Bool
    }

    private func startDownload() {
        if let links = patternLinks {
            if downloadManager.startDownloads(links, outputPath: outputPath, advanced: useAdvancedMode) {
                dismiss()
            } else {
                validationError = downloadManager.lastStartError
            }
            return
        }
        let ok = downloadManager.startDownload(
            url: singleLink, outputPath: outputPath,
            advanced: useAdvancedMode, verifyISO: verifyChecksum,
            expectedSHA256: expectedSHA256
        )
        if ok { dismiss() } else { validationError = downloadManager.lastStartError }
    }
}

#if DEBUG
#Preview {
    SettingsView().environmentObject(DownloadManager.shared).environmentObject(UpdateManager.shared)
}
#endif
