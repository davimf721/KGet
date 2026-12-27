//
//  MenuBarView.swift
//  KGet
//
//  Menu bar popover — full liquid glass redesign
//

import SwiftUI

struct MenuBarView: View {
    @EnvironmentObject var downloadManager: DownloadManager
    @State private var quickURL = ""
    @FocusState private var inputFocused: Bool

    /// Rows the panel lists. Paused downloads stay so they can be resumed here.
    private static let maxRows = 4

    private var inFlightDownloads: [Download] {
        downloadManager.downloads.filter(\.isInFlight)
    }

    private var panelDownloads: [Download] {
        Array(inFlightDownloads.prefix(Self.maxRows))
    }

    private var downloadingCount: Int {
        downloadManager.downloads.filter { $0.status == .downloading }.count
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            headerSection
            Divider().opacity(0.35)
            Notices()
            quickInputSection
            Divider().opacity(0.35)
            downloadsSection
            Divider().opacity(0.35)
            QueueServiceRow()
            Divider().opacity(0.35)
            footerSection
        }
        .frame(width: 340)
        .background(.ultraThinMaterial)
    }

    // MARK: - Header

    private var headerSection: some View {
        HStack(spacing: 12) {
            // App icon in glass container
            ZStack {
                RoundedRectangle(cornerRadius: 10)
                    .fill(.ultraThinMaterial)
                    .overlay {
                        RoundedRectangle(cornerRadius: 10)
                            .fill(LinearGradient(
                                colors: [.white.opacity(0.20), .white.opacity(0.04)],
                                startPoint: .topLeading, endPoint: .bottomTrailing
                            ))
                    }
                    .overlay {
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(
                                LinearGradient(
                                    colors: [.white.opacity(0.40), .white.opacity(0.08)],
                                    startPoint: .topLeading, endPoint: .bottomTrailing
                                ),
                                lineWidth: 0.75
                            )
                    }
                    .frame(width: 36, height: 36)
                    .shadow(color: .black.opacity(0.12), radius: 6, y: 2)

                LogoView().frame(width: 26, height: 26)
            }

            VStack(alignment: .leading, spacing: 1) {
                Text("KGet")
                    .font(.system(size: 14, weight: .semibold))
                Text("Download Manager")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }

            Spacer()

            // Active badge
            let activeCount = downloadingCount
            if activeCount > 0 {
                HStack(spacing: 4) {
                    Circle()
                        .fill(Color.accentColor)
                        .frame(width: 6, height: 6)
                        .shadow(color: .accentColor.opacity(0.7), radius: 3)
                    Text("\(activeCount)")
                        .font(.system(size: 11, weight: .semibold, design: .rounded))
                        .foregroundStyle(Color.accentColor)
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(Color.accentColor.opacity(0.12))
                .clipShape(Capsule())
                .overlay { Capsule().strokeBorder(Color.accentColor.opacity(0.25), lineWidth: 0.5) }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }

    // MARK: - Quick Input

    private var quickInputSection: some View {
        HStack(spacing: 8) {
            // Glass pill input
            HStack(spacing: 8) {
                Image(systemName: "arrow.down.circle.fill")
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(
                        LinearGradient(
                            colors: [Color.accentColor, Color.accentColor.opacity(0.7)],
                            startPoint: .top, endPoint: .bottom
                        )
                    )

                TextField("Quick download URL…", text: $quickURL)
                    .textFieldStyle(.plain)
                    .focused($inputFocused)
                    .font(.system(size: 13))
                    .onSubmit {
                        guard !quickURL.isEmpty else { return }
                        downloadManager.startOrList(quickURL)
                        quickURL = ""
                    }

                if !quickURL.isEmpty {
                    Button { quickURL = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(.tertiary)
                    }.buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 8)
            .background {
                ZStack {
                    RoundedRectangle(cornerRadius: 18)
                        .fill(.ultraThinMaterial)
                    RoundedRectangle(cornerRadius: 18)
                        .fill(LinearGradient(
                            colors: [.white.opacity(inputFocused ? 0.14 : 0.08), .white.opacity(0.02)],
                            startPoint: .topLeading, endPoint: .bottomTrailing
                        ))
                }
            }
            .overlay {
                RoundedRectangle(cornerRadius: 18)
                    .strokeBorder(
                        LinearGradient(
                            colors: [
                                inputFocused ? Color.accentColor.opacity(0.6) : Color.white.opacity(0.30),
                                Color.white.opacity(0.06)
                            ],
                            startPoint: .topLeading, endPoint: .bottomTrailing
                        ),
                        lineWidth: inputFocused ? 1.0 : 0.75
                    )
            }
            .shadow(color: .black.opacity(0.06), radius: 4, y: 2)
            .animation(.easeInOut(duration: 0.15), value: inputFocused)

            // Paste button
            Button {
                if let string = NSPasteboard.general.string(forType: .string) {
                    downloadManager.startOrList(string)
                }
            } label: {
                Image(systemName: "doc.on.clipboard")
                    .font(.system(size: 14))
                    .foregroundStyle(.secondary)
                    .frame(width: 32, height: 32)
                    .background(.ultraThinMaterial)
                    .overlay {
                        RoundedRectangle(cornerRadius: 8)
                            .strokeBorder(Color.white.opacity(0.20), lineWidth: 0.75)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .help("Download from clipboard")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    // MARK: - Downloads Section

    private var downloadsSection: some View {
        VStack(alignment: .leading, spacing: 0) {
            if panelDownloads.isEmpty {
                HStack(spacing: 10) {
                    ZStack {
                        Circle().fill(.ultraThinMaterial)
                            .overlay { Circle().fill(Color.white.opacity(0.06)) }
                            .frame(width: 28, height: 28)
                        Image(systemName: "tray")
                            .font(.system(size: 12)).foregroundStyle(.tertiary)
                    }
                    Text("No active downloads")
                        .font(.system(size: 12)).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 14)
                .padding(.vertical, 13)
            } else {
                bulkControls
                VStack(spacing: 6) {
                    ForEach(panelDownloads) { dl in
                        MenuBarDownloadRow(download: dl)
                    }
                }
                .padding(.horizontal, 10)
                .padding(.bottom, 10)

                let hidden = inFlightDownloads.count - panelDownloads.count
                if hidden > 0 {
                    Text("\(hidden) more in the main window")
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 14)
                        .padding(.bottom, 10)
                }
            }
        }
    }

    /// "Pause All" / "Resume All". They act on every download, not only the
    /// rows shown, and are disabled (not hidden) when nothing applies.
    private var bulkControls: some View {
        let canPauseAny = downloadManager.downloads.contains(where: \.canPause)
        let canResumeAny = downloadManager.downloads.contains(where: \.canResume)
        return HStack(spacing: 6) {
            Text("Downloads")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.secondary)
            Spacer()
            Button("Pause All") { downloadManager.pauseAll() }
                .buttonStyle(GlassButtonStyle())
                .disabled(!canPauseAny)
                .help("Pause every download that can be paused")
            Button("Resume All") { downloadManager.resumeAll() }
                .buttonStyle(GlassButtonStyle())
                .disabled(!canResumeAny)
                .help("Resume every paused download")
        }
        .padding(.horizontal, 14)
        .padding(.top, 10)
        .padding(.bottom, 8)
    }

    // MARK: - Footer

    private var footerSection: some View {
        HStack(spacing: 6) {
            // Stats pills
            let active    = downloadManager.downloads.filter { $0.status == .downloading }.count
            let completed = downloadManager.downloads.filter { $0.status == .completed }.count

            // Only the numbers when the words do not fit in one line.
            ViewThatFits(in: .horizontal) {
                statPills(active, completed, words: true)
                statPills(active, completed, words: false)
            }

            Spacer(minLength: 0)

            // Action buttons
            HStack(spacing: 6) {
                Button("Open") {
                    NSApp.activate(ignoringOtherApps: true)
                    if let w = NSApp.windows.first(where: { $0.title.contains("KGet") || $0.isMainWindow }) {
                        w.makeKeyAndOrderFront(nil)
                    }
                }
                .buttonStyle(GlassButtonStyle())

                Button("Quit") { NSApplication.shared.terminate(nil) }
                    .buttonStyle(GlassButtonStyle(isDestructive: true))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }

    private func statPills(_ active: Int, _ completed: Int, words: Bool) -> some View {
        HStack(spacing: 6) {
            statPill(icon: "arrow.down", count: active, what: "downloading", words: words, color: .accentColor)
            statPill(icon: "checkmark", count: completed, what: "completed", words: words, color: .green)
        }
    }

    private func statPill(icon: String, count: Int, what: String, words: Bool, color: Color) -> some View {
        let color = count > 0 ? color : .secondary
        return HStack(spacing: 4) {
            Image(systemName: icon).font(.system(size: 9, weight: .semibold))
            Text(words ? "\(count) \(what)" : "\(count)").font(.system(size: 10, weight: .medium)).lineLimit(1)
        }
        .help("\(count) \(what)")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(count) \(what)")
        .foregroundStyle(color)
        .padding(.horizontal, 7)
        .padding(.vertical, 4)
        .background(color.opacity(0.10))
        .clipShape(Capsule())
        .overlay { Capsule().strokeBorder(color.opacity(0.20), lineWidth: 0.5) }
    }
}

// MARK: - Glass Button Style

struct GlassButtonStyle: ButtonStyle {
    var isDestructive: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        GlassButtonBody(configuration: configuration, isDestructive: isDestructive)
    }
}

private struct GlassButtonBody: View {
    let configuration: ButtonStyleConfiguration
    let isDestructive: Bool
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        configuration.label
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(isDestructive ? Color.red : Color.primary)
            .padding(.horizontal, 12)
            .padding(.vertical, 5)
            .background {
                ZStack {
                    RoundedRectangle(cornerRadius: 7)
                        .fill(.ultraThinMaterial)
                    RoundedRectangle(cornerRadius: 7)
                        .fill(Color.white.opacity(configuration.isPressed ? 0.05 : 0.10))
                }
            }
            .overlay {
                RoundedRectangle(cornerRadius: 7)
                    .strokeBorder(
                        LinearGradient(
                            colors: [Color.white.opacity(0.35), Color.white.opacity(0.08)],
                            startPoint: .topLeading, endPoint: .bottomTrailing
                        ),
                        lineWidth: 0.75
                    )
            }
            .scaleEffect(configuration.isPressed ? 0.97 : 1.0)
            .opacity(isEnabled ? 1.0 : 0.45)
            .animation(.easeInOut(duration: 0.1), value: configuration.isPressed)
    }
}

// MARK: - Menu Bar Download Row

struct MenuBarDownloadRow: View {
    @EnvironmentObject var downloadManager: DownloadManager
    let download: Download
    @State private var isHovered = false

    private var dotColor: Color {
        download.status == .paused ? .yellow : .accentColor
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 8) {
                // Animated status dot
                ZStack {
                    Circle().fill(dotColor.opacity(0.22)).frame(width: 10, height: 10)
                    Circle().fill(dotColor).frame(width: 6, height: 6)
                }
                .shadow(color: dotColor.opacity(0.55), radius: 3)

                Text(download.filename)
                    .font(.system(size: 12, weight: .medium))
                    .lineLimit(1)

                Spacer()

                Text("\(Int(download.shownProgress))%")
                    .font(.system(size: 11, weight: .semibold, design: .monospaced))
                    .foregroundStyle(dotColor)

                controls
            }

            LiquidProgressBar(progress: download.shownProgress / 100.0, color: dotColor)
                .frame(height: 4)

            if download.status != .downloading {
                Text(download.startsAt ?? download.status.displayName)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            } else if !download.speed.isEmpty || !download.eta.isEmpty {
                HStack(spacing: 10) {
                    if !download.speed.isEmpty {
                        HStack(spacing: 3) {
                            Image(systemName: "arrow.down").font(.system(size: 9))
                            Text(download.speed).monospacedDigit()
                        }.foregroundStyle(.secondary)
                    }
                    if !download.eta.isEmpty {
                        HStack(spacing: 3) {
                            Image(systemName: "clock").font(.system(size: 9))
                            Text(download.eta).monospacedDigit()
                        }.foregroundStyle(.secondary)
                    }
                }
                .font(.caption2)
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 9)
        .glassCard(cornerRadius: 9, isHovered: isHovered)
        .onHover { isHovered = $0 }
        .animation(.easeInOut(duration: 0.15), value: isHovered)
    }

    /// Same actions and rules as the main window's row (see `Download.canPause` etc.).
    private var controls: some View {
        HStack(spacing: 2) {
            if download.canPause {
                controlButton("pause.circle", label: "Pause", color: .yellow) {
                    downloadManager.pauseDownload(download)
                }
            }
            if download.canResume {
                controlButton("play.circle", label: "Resume", color: .accentColor) {
                    downloadManager.resumeDownload(download)
                }
            }
            if download.canCancel {
                controlButton("stop.circle", label: "Cancel", color: .red) {
                    downloadManager.cancelDownload(download)
                }
            }
        }
    }

    private func controlButton(_ symbol: String, label: String, color: Color,
                               action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 14))
                .foregroundStyle(color)
                .frame(width: 22, height: 22)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel("\(label) \(download.filename)")
    }
}

#if DEBUG
#Preview {
    MenuBarView().environmentObject(DownloadManager.shared).environmentObject(UpdateManager.shared)
}
#endif
