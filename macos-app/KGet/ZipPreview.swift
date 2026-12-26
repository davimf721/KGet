//
//  ZipPreview.swift
//  KGet
//
//  Shows what is inside a remote ZIP without downloading it. kget-bin reads
//  the archive's index (`--preview-zip --jsonl`); only its `zip_preview` and
//  `error` events are used. The preview was contributed by yehia2amer (#16).
//

import SwiftUI

struct ZipContents: Equatable {
    struct Entry: Identifiable, Equatable {
        let id: Int
        let name: String
        let size: Int64
    }

    /// Files only; folders are part of the names.
    let entries: [Entry]
    let size: Int64
    let compressedSize: Int64

    init?(_ event: KEvent) {
        guard event.event == "zip_preview", event.raw["entries"] is [[String: Any]] else { return nil }
        entries = event.array("entries").enumerated().compactMap { index, entry in
            guard entry["is_directory"] as? Bool != true, let name = entry["name"] as? String else { return nil }
            return Entry(id: index, name: Self.visible(name), size: Self.bytes(entry["uncompressed_size"]))
        }
        size = Self.bytes(event.raw["size"])
        compressedSize = Self.bytes(event.raw["compressed_size"])
    }

    /// Sizes come from the archive, so they can be absurd.
    private static func bytes(_ value: Any?) -> Int64 {
        guard let number = value as? NSNumber else { return 0 }
        return Int64(clamping: number.uint64Value)
    }

    /// Names are shown as stored, but line breaks and characters that change
    /// the direction of the text could make one file look like another.
    static func visible(_ name: String) -> String {
        String(String.UnicodeScalarView(name.unicodeScalars.map { scalar in
            // Joiners are part of normal text, such as Persian.
            if scalar == "\u{200C}" || scalar == "\u{200D}" { return scalar }
            switch scalar.properties.generalCategory {
            case .control, .format, .lineSeparator, .paragraphSeparator: return "\u{FFFD}"
            default: return scalar
            }
        }))
    }
}

/// Main queue only.
final class ZipPreview: ObservableObject {
    enum State: Equatable {
        case idle
        case loading
        case loaded(ZipContents)
        case failed(String)
    }

    @Published private(set) var state: State = .idle
    private var process: Process?

    /// Only links kget can preview and that name a ZIP.
    static func isAvailable(for link: String) -> Bool {
        guard let url = URL(string: link.trimmingCharacters(in: .whitespacesAndNewlines)),
              ["http", "https"].contains(url.scheme?.lowercased()) else { return false }
        return url.pathExtension.lowercased() == "zip"
    }

    func load(_ link: String, binary: String?, environment: [String: String]) {
        cancel()
        guard let binary else {
            state = .failed("KGet's download engine (kget-bin) was not found. Install KGet again.")
            return
        }
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: binary)
        process.arguments = ["--preview-zip", "--jsonl", "--", link.trimmingCharacters(in: .whitespacesAndNewlines)]
        process.environment = environment
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch {
            state = .failed(error.localizedDescription)
            return
        }
        self.process = process
        state = .loading
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            let result = Self.result(of: data)
            DispatchQueue.main.async {
                // A cancelled preview, or one of an earlier link.
                guard let self, self.process === process else { return }
                self.process = nil
                self.state = result
            }
        }
    }

    func cancel() {
        if let process, process.isRunning { process.terminate() }
        process = nil
        state = .idle
    }

    deinit {
        if let process, process.isRunning { process.terminate() }
    }

    /// Links in a message, down to the server and the path.
    static func shortLinks(in message: String) -> String {
        message.replacingOccurrences(
            of: #"([A-Za-z][A-Za-z0-9+.-]*://)(?:[^\s/?#]*@)?([^\s?#]*)(?:[?#]\S*?(?=\)?(?:\s|$)))?"#,
            with: "$1$2", options: .regularExpression)
    }

    private static func result(of output: Data) -> State {
        for line in String(decoding: output, as: UTF8.self).split(separator: "\n") {
            guard let event = KEvent(line: String(line)) else { continue }
            if let contents = ZipContents(event) { return .loaded(contents) }
            if event.event == "error", let message = event.string("message") {
                return .failed(shortLinks(in: message))
            }
        }
        return .failed("KGet could not read this ZIP.")
    }
}

// MARK: - Views

/// The row of the New Download sheet.
struct ZipPreviewRow: View {
    @EnvironmentObject var downloadManager: DownloadManager
    let link: String
    @StateObject private var preview = ZipPreview()
    @State private var showsContents = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            GlassRow(icon: "doc.zipper", iconColor: .indigo, title: "ZIP contents",
                     subtitle: "See the files before downloading") {
                if preview.state == .loading {
                    ProgressView().controlSize(.small).accessibilityLabel("Reading the ZIP")
                    Button("Stop") { preview.cancel() }
                } else {
                    Button("Show Files…") {
                        if case .loaded = preview.state { showsContents = true } else {
                            preview.load(link, binary: downloadManager.kgetBinaryPath(),
                                         environment: downloadManager.buildEnvironment())
                        }
                    }
                }
            }
            if case .failed(let message) = preview.state {
                Label(message, systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14).padding(.bottom, 10)
            }
        }
        .controlSize(.small)
        .onChange(of: preview.state) { state in
            if case .loaded = state { showsContents = true }
        }
        .onChange(of: link) { _ in preview.cancel() }
        .onDisappear { preview.cancel() }
        .sheet(isPresented: $showsContents) {
            if case .loaded(let contents) = preview.state { ZipContentsView(link: link, contents: contents) }
        }
    }
}

struct ZipContentsView: View {
    let link: String
    let contents: ZipContents
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                // The name only: a link can hold access data.
                Text(ZipContents.visible(FilenameExtractor.extract(from: link)))
                    .font(.headline).lineLimit(1).truncationMode(.middle)
                Text(contents.summary).font(.callout).foregroundStyle(.secondary)
            }
            List(contents.entries) { entry in
                HStack(spacing: 12) {
                    Text(entry.name).lineLimit(1).truncationMode(.middle).help(entry.name)
                    Spacer(minLength: 8)
                    Text(ZipContents.format(entry.size)).foregroundStyle(.secondary).monospacedDigit()
                }
                .font(.system(size: 12))
                .accessibilityElement(children: .combine)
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

extension ZipContents {
    static func format(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }

    var summary: String {
        if entries.isEmpty { return "This ZIP has no files." }
        let files = entries.count == 1 ? "1 file" : "\(entries.count.formatted()) files"
        return "\(files), \(Self.format(size)) after extracting (\(Self.format(compressedSize)) compressed)"
    }
}
