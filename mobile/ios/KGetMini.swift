// The smallest iOS app over kget-ffi: one URL, one download, its progress.
// A proof for the bindings, not the final app. Build it with run-simulator.sh.

import SwiftUI

/// Hands the engine's events, sent on its own thread, to the main one.
final class Listener: KgetEventListener, @unchecked Sendable {
    private let handle: @MainActor (JobEventRecord) -> Void

    init(_ handle: @escaping @MainActor (JobEventRecord) -> Void) { self.handle = handle }

    func onEvent(event: JobEventRecord) {
        DispatchQueue.main.async { self.handle(event) }
    }
}

@MainActor
final class Model: ObservableObject {
    @Published var url = UserDefaults.standard.string(forKey: "url") ?? "https://proof.ovh.net/files/10Mb.dat"
    @Published var state: JobState?
    @Published var progress = Model.noProgress
    @Published var message = ""

    private static let noProgress = JobProgressRecord(
        bytes: 0, total: nil, percent: nil, speedBps: 0, etaSecs: nil, torrent: nil)
    private var engine: KgetEngine?
    private var job: UInt64?

    var isActive: Bool { state.map { !jobStateIsFinished(state: $0) } ?? false }

    init() {
        let config = URL.applicationSupportDirectory.appending(path: "kget").path
        do {
            let engine = try KgetEngine(configDir: config)
            // The engine keeps the listener, so the listener must not keep us.
            engine.setListener(listener: Listener { [weak self] in self?.receive($0) })
            self.engine = engine
        } catch {
            message = "The engine did not start: \(error)"
            log(message)
        }
        // For run-simulator.sh: `-url <link> -autostart YES`.
        if UserDefaults.standard.bool(forKey: "autostart") { start() }
    }

    func start() {
        guard let engine else { return }
        message = ""
        // Nothing of the last download stays on the screen.
        state = nil
        progress = Self.noProgress
        // The current directory of an iOS app is `/`: always say where to save.
        let folder = URL.documentsDirectory.path + "/"
        do {
            job = try engine.submit(request: DownloadRequest(url: url, output: folder, overwrite: .rename))
        } catch {
            message = "\(error)"
            log("error \(message)")
        }
    }

    func pause() { act { try $0.pause(id: $1) } }
    func resume() { act { try $0.resume(id: $1) } }

    private func act(_ body: (KgetEngine, UInt64) throws -> Void) {
        guard let engine, let job else { return }
        do { try body(engine, job) } catch { message = "\(error)" }
    }

    private func receive(_ event: JobEventRecord) {
        switch event {
        case .stateChanged(let id, let state, let error) where id == job:
            self.state = state
            log("state \(state)")
            if let error {
                message = error
                log("error \(error)")
            }
        case .progress(let id, let progress) where id == job:
            self.progress = progress
            log("progress \(progress.bytes)")
        case .saved(let id, let path, let bytes) where id == job:
            message = "Saved \((path as NSString).lastPathComponent)"
            progress.bytes = bytes
            progress.percent = 100
            log("saved \(bytes) \(path)")
        default:
            break
        }
    }

    /// Read by run-simulator.sh.
    private func log(_ line: String) {
        print("KGET \(line)")
        fflush(stdout)
    }
}

struct ContentView: View {
    @StateObject private var model = Model()

    var body: some View {
        NavigationStack {
            Form {
                TextField("URL", text: $model.url, axis: .vertical)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                if model.state == .paused {
                    Button("Resume", action: model.resume)
                } else if model.isActive {
                    Button("Pause", action: model.pause)
                } else {
                    Button("Download", action: model.start).disabled(model.url.isEmpty)
                }
                if let state = model.state {
                    Section("\(state)".capitalized) {
                        if let percent = model.progress.percent {
                            ProgressView(value: min(max(percent, 0), 100), total: 100)
                        } else if model.isActive {
                            ProgressView()
                        }
                        Text(size).monospacedDigit()
                    }
                }
                if !model.message.isEmpty { Text(model.message) }
            }
            .navigationTitle("KGet \(kgetVersion())")
        }
    }

    private var size: String {
        let format = { (n: UInt64) in Int64(clamping: n).formatted(.byteCount(style: .file)) }
        let done = format(model.progress.bytes)
        let total = model.progress.total.map { " of \(format($0))" } ?? ""
        let speed = model.isActive ? ", \(format(model.progress.speedBps))/s" : ""
        return done + total + speed
    }
}

@main
struct KGetMini: App {
    var body: some Scene { WindowGroup { ContentView() } }
}
