//
//  SharedSettings.swift
//  KGet
//
//  The settings the daemon and the command line also use. They live in
//  config.json: `kget config set KEY VALUE --json` writes them and tells the
//  running daemon (events `config` and `error`).
//

import Foundation

enum SharedSetting: String, CaseIterable {
    case folder = "daemon.download_dir"
    case ytdlp = "ytdlp_path"
    case limit = "bandwidth.limit"
    case referer = "optimization.auto_referer"
    case hideSecrets = "privacy.hide_link_secrets"

    /// What the app knows about the value in config.json.
    enum Sync: String {
        case pending // changed here and not written yet, also if the app quit
        case saved
    }

    /// Nil until the setting was changed here or taken from config.json.
    var sync: Sync? {
        get { UserDefaults.standard.string(forKey: "sharedSetting.\(rawValue)").flatMap(Sync.init) }
        nonmutating set { UserDefaults.standard.set(newValue?.rawValue, forKey: "sharedSetting.\(rawValue)") }
    }
}

struct SettingNotice: Equatable {
    let message: String
    /// Restarting the queue makes the setting valid.
    let canRestart: Bool
}

extension DownloadManager {
    // MARK: Values

    /// The value as `kget config set` takes it; empty is the default.
    private func value(of setting: SharedSetting) -> String {
        switch setting {
        case .folder: return defaultDownloadPath.path
        case .ytdlp: return ytdlpPath.trimmingCharacters(in: .whitespacesAndNewlines)
        case .limit: return speedLimitBytesPerSecond().map(String.init) ?? ""
        case .referer: return String(autoReferer)
        case .hideSecrets: return String(hideLinkSecrets)
        }
    }

    private func isDefault(_ setting: SharedSetting) -> Bool {
        if setting == .referer { return autoReferer }
        if setting == .hideSecrets { return hideLinkSecrets }
        guard setting == .folder else { return value(of: setting).isEmpty }
        let downloads = FileManager.default.urls(for: .downloadsDirectory, in: .userDomainMask).first
        return defaultDownloadPath.path == downloads?.path
    }

    private static func storedValue(of setting: SharedSetting, in config: [String: Any]) -> Any? {
        let value = setting.rawValue.split(separator: ".").reduce(config as Any?) { object, key in
            (object as? [String: Any])?[String(key)]
        }
        return value is NSNull ? nil : value
    }

    /// Takes the value another program saved. Not for the folder: files would
    /// start going elsewhere unnoticed, so `folderNotice` shows the difference.
    private func adopt(_ stored: Any?, for setting: SharedSetting) {
        switch setting {
        case .folder: return
        case .ytdlp:
            let path = stored as? String ?? ""
            if path != value(of: .ytdlp) { ytdlpPath = path }
        case .referer:
            autoReferer = stored as? Bool ?? true
        case .hideSecrets:
            hideLinkSecrets = stored as? Bool ?? true
        case .limit:
            let bytes = (stored as? NSNumber).map { Int(clamping: $0.uint64Value) } ?? 0
            if bytes != speedLimitBytesPerSecond() ?? 0 {
                // Rounded up: a small limit must not turn into "unlimited".
                speedLimitKBPerSecond = bytes == 0 ? "" : String((bytes - 1) / 1024 + 1)
            }
        }
    }

    // MARK: Reading and writing

    /// Nil when the file exists and cannot be read: nothing to take from it.
    private static func storedConfig() -> [String: Any]? {
        let file = URL(fileURLWithPath: DaemonConnection.configFolder()).appendingPathComponent("config.json")
        guard FileManager.default.fileExists(atPath: file.path) else { return [:] }
        return (try? Data(contentsOf: file)).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
    }

    /// The person may have turned `hideSecrets` off in a config.json that does
    /// not say it well. Links saved whole stay so: removing has no way back.
    static var hidingIsInDoubt: Bool {
        guard let config = storedConfig() else { return true }
        return storedValue(of: .hideSecrets, in: config).map { !($0 is Bool) } ?? false
    }

    /// Writes what was changed here, and takes what another program changed.
    /// `done` runs when nothing is left to write.
    func syncSharedSettings(then done: @escaping () -> Void = {}) {
        let config = Self.storedConfig()
        let group = DispatchGroup()
        for setting in SharedSetting.allCases {
            var write = setting.sync == .pending
            if !write, let config {
                let stored = Self.storedValue(of: setting, in: config)
                if stored != nil || setting.sync == .saved {
                    adopt(stored, for: setting)
                    if setting != .folder { setting.sync = .saved }
                } else {
                    // From a version that kept it only in the app.
                    write = !isDefault(setting)
                }
            }
            if write {
                group.enter()
                writeSharedSetting(setting) { group.leave() }
            }
        }
        saveSettings()
        group.notify(queue: .main, execute: done)
    }

    /// Writes `setting` once the person stops typing.
    func sharedSettingChanged(_ setting: SharedSetting) {
        saveSettings()
        setting.sync = .pending
        settingEdits[setting, default: 0] += 1
        let edit = settingEdits[setting]
        DispatchQueue.main.asyncAfter(deadline: .now() + settingDelay) { [weak self] in
            guard let self, self.settingEdits[setting] == edit else { return }
            self.writeSharedSetting(setting)
        }
    }

    private func writeSharedSetting(_ setting: SharedSetting, then done: @escaping () -> Void = {}) {
        guard let binary = kgetBinaryPath() else {
            settingNotices[setting] = SettingNotice(
                message: "Not saved for the download queue: kget-bin is missing. Install KGet again.", canRestart: false)
            return done()
        }
        let value = value(of: setting), edit = settingEdits[setting], environment = buildEnvironment()
        // One at a time, so the last change is the last one written. It may
        // take seconds if the daemon does not answer.
        settingWrites.async { [weak self] in
            let answer = Self.run(binary, ["config", "set", "--json", "--", setting.rawValue, value], environment)
            DispatchQueue.main.async {
                defer { done() }
                guard let self, self.settingEdits[setting] == edit else { return } // a newer change follows
                if answer?.event == "config" { setting.sync = .saved }
                self.settingNotices[setting] = Self.notice(for: answer)
                // Turned on, it cleaned the history.
                if setting == .hideSecrets {
                    self.loadHistory()
                    self.countCleanedLinks()
                }
            }
        }
    }

    /// The event kget answered with, one of `events`.
    static func run(_ binary: String, _ arguments: [String], _ environment: [String: String],
                    events: Set<String> = ["config", "error"]) -> KEvent? {
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: binary)
        process.arguments = arguments
        process.environment = environment
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return nil }
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        return String(decoding: data, as: UTF8.self).split(separator: "\n")
            .compactMap { KEvent(line: String($0)) }
            .first { events.contains($0.event) }
    }

    static func notice(for answer: KEvent?) -> SettingNotice? {
        guard let answer, answer.event == "config" else {
            let reason = answer?.string("message") ?? "kget-bin gave no answer."
            return SettingNotice(message: "Not saved for the download queue: \(reason)", canRestart: false)
        }
        switch answer.string("daemon") {
        case "restart_required":
            // For the folder, `folderNotice` knows whether it matters.
            guard answer.string("key") != SharedSetting.folder.rawValue else { return nil }
            return SettingNotice(message: "Saved. The download queue uses it after a restart.", canRestart: true)
        case "failed":
            let reason = answer.string("daemon_message").map { " (\($0))" } ?? ""
            return SettingNotice(message: "Saved, but the download queue does not use it yet\(reason).", canRestart: true)
        default:
            return nil
        }
    }

    // MARK: The queue's folder

    /// Set when the queue would refuse the folder chosen in the app.
    var folderNotice: SettingNotice? {
        if let notice = settingNotices[.folder], !notice.canRestart { return notice }
        guard queueState == .connected, let root = queue.folder,
              !Self.isInside(defaultDownloadPath.path, root) else { return nil }
        return SettingNotice(message: "The download queue saves only in “\(root)”. To use the folder above, "
            + "restart the queue.", canRestart: true)
    }

    static func isInside(_ path: String, _ folder: String) -> Bool {
        func parts(_ path: String) -> [String] {
            guard let real = realpath(path, nil) else { return URL(fileURLWithPath: path).standardized.pathComponents }
            defer { free(real) }
            return URL(fileURLWithPath: String(cString: real)).pathComponents
        }
        return parts(path).starts(with: parts(folder))
    }

    /// Stops the daemon and starts it again, so it reads config.json. Its
    /// downloads are saved and go on. With `useFolder`, the app's folder
    /// replaces the one in config.json. The notices go away once another
    /// daemon answers: one that is frozen does not stop.
    func restartQueue(useFolder: Bool) {
        guard !restartingQueue, let binary = kgetBinaryPath() else { return }
        restartingQueue = true
        restartedFrom = queueDaemon?.process
        let environment = buildEnvironment()
        let restart = { [weak self] in
            guard let self else { return }
            self.queue.disconnect()
            self.settingWrites.async {
                _ = Self.run(binary, ["daemon", "stop"], environment)
                DispatchQueue.main.async {
                    self.restartingQueue = false
                    self.startQueue()
                }
            }
        }
        if useFolder { writeSharedSetting(.folder, then: restart) } else { restart() }
    }
}
