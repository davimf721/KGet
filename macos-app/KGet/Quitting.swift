//
//  Quitting.swift
//  KGet
//
//  What happens to the downloads when the person quits the app. Closing the
//  window never touches them.
//

import AppKit

enum QuitChoice { case goOn, pause, cancel }

/// What the person sees when quitting; tests answer in their place.
protocol QuitPrompts {
    /// `queued` downloads can go on without the app; `own` run in it, and
    /// `signIn` of those have a password or a secret, which is not kept.
    func ask(queued: Int, own: Int, signIn: Int) -> QuitChoice
    /// Waits until `left` is 0, showing it if that takes long. False when the
    /// person changes their mind about quitting.
    func wait(_ title: String, left: @escaping () -> Int, text: @escaping (Int) -> String) -> Bool
}

extension DownloadManager {
    private func isActive(_ download: Download) -> Bool {
        download.isInFlight && download.status != .paused && download.startsAt == nil
    }

    /// In the daemon, or on their way to it.
    var activeInQueue: [Download] {
        downloads.filter {
            isActive($0) && ($0.queueJobId != nil ? queueState == .connected : unconfirmed[$0.id] != nil)
        }
    }

    private var activeHere: [Download] {
        downloads.filter { isActive($0) && $0.queueJobId == nil && unconfirmed[$0.id] == nil }
    }

    /// Asks what to do with the running downloads and does it. False: the
    /// app stays open. Not from a block of the main queue, which could not
    /// serve the daemon's answers meanwhile.
    func quit(asking prompts: QuitPrompts) -> Bool {
        let queued = activeInQueue.count, own = activeHere
        var choice = QuitChoice.goOn
        if queued + own.count > 0 {
            choice = prompts.ask(queued: queued, own: own.count, signIn: own.filter(hasAccessData).count)
        }
        if choice == .cancel { return false }

        let sent = prompts.wait("Adding links to the download queue…", left: { self.unconfirmed.count }) {
            "\($0) left. If you quit now, KGet does not download \($0 == 1 ? "it" : "them")."
        }
        guard sent else { return false }
        if choice == .pause {
            var asked = Set<UInt64>()
            let paused = prompts.wait("Pausing downloads…", left: { self.pauseQueue(&asked) }) {
                let they = $0 == 1 ? "it goes" : "they go"
                return self.queueState == .connected
                    ? "\($0) left. If you quit now, \(they) on in the background."
                    : "The download queue stopped with \($0) left. If you quit now, \(they) on when it starts again."
            }
            guard paused else { return false }
        }
        // Paused ones too: they are only in this app's list.
        guard !ownUnfinished.isEmpty else { return true }
        var stopped = false
        stopOwn(goOnLater: choice != .pause) { stopped = true }
        let done = prompts.wait("Stopping downloads…", left: { stopped ? 0 : 1 }) { _ in
            "KGet is saving how far they got."
        }
        if !done { resumeAfterUpdate() }
        return done
    }

    /// Pauses some more jobs and returns how many are still active. Those
    /// that wait go first: a paused one that ran would let them start.
    private func pauseQueue(_ asked: inout Set<UInt64>) -> Int {
        let active = downloads.filter { $0.queueJobId != nil && isActive($0) }
        guard queueState == .connected else {
            // Nothing is paused without the daemon; ask again if it returns.
            asked.removeAll()
            return active.count
        }
        let ids = (active.filter { $0.status == .pending } + active.filter { $0.status != .pending })
            .compactMap(\.queueJobId)
        // A few at a time, so none waits too long for its answer.
        let free = 50 - ids.filter(asked.contains).count
        for id in ids.filter({ !asked.contains($0) }).prefix(max(free, 0)) {
            asked.insert(id)
            queueAction("pause", id)
        }
        return active.count
    }
}

struct QuitAlerts: QuitPrompts {
    func ask(queued: Int, own: Int, signIn: Int) -> QuitChoice {
        let alert = NSAlert()
        alert.messageText = Self.title(queued + own)
        alert.informativeText = Self.text(queued: queued, own: own, signIn: signIn)
        let choices: [(String, QuitChoice)] = queued > 0
            ? [("Continue in Background", .goOn), ("Pause and Quit", .pause), ("Cancel", .cancel)]
            : [("Quit", .goOn), ("Cancel", .cancel)]
        choices.forEach { alert.addButton(withTitle: $0.0) }
        NSApp.activate(ignoringOtherApps: true) // it may run only in the menu bar
        let index = alert.runModal().rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
        return choices.indices.contains(index) ? choices[index].1 : .cancel
    }

    static func title(_ count: Int) -> String {
        "Quit while \(count == 1 ? "a download is" : "\(count) downloads are") in progress?"
    }

    static func text(queued: Int, own: Int, signIn: Int) -> String {
        let text = text(queued: queued, own: own)
        return text + notKept(signIn)
    }

    static func notKept(_ signIn: Int) -> String {
        guard signIn > 0 else { return "" }
        return "\n\nFor your safety, KGet does not keep passwords or the secrets of links: "
            + (signIn == 1 ? "one download needs its link" : "\(signIn) downloads need their links") + " added again."
    }

    private static func text(queued: Int, own: Int) -> String {
        let one = queued + own == 1
        if queued == 0 {
            return one ? "It runs in the app, so it stops now. It goes on when you open KGet again."
                : "They run in the app, so they stop now. They go on when you open KGet again."
        }
        let text = "The download queue can go on while KGet is closed. If you pause, resume "
            + "\(one ? "it" : "them") from the list later."
        guard own > 0 else { return text }
        return text + (own == 1 ? "\n\nOne of them runs in the app and stops" : "\n\n\(own) of them run in the app and stop")
            + " in both cases. If you do not pause, \(own == 1 ? "it goes" : "they go") on when you open KGet again."
    }

    func wait(_ title: String, left: @escaping () -> Int, text: @escaping (Int) -> String) -> Bool {
        // Usually it takes less than this, and a window would only flash.
        let quiet = Date().addingTimeInterval(1)
        var count = left()
        while count > 0, Date() < quiet {
            RunLoop.main.run(mode: .modalPanel, before: Date().addingTimeInterval(0.05))
            count = left()
        }
        guard count > 0 else { return true }

        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text(count)
        alert.addButton(withTitle: "Quit Now").keyEquivalent = ""
        alert.addButton(withTitle: "Cancel")
        let timer = Timer(timeInterval: 0.1, repeats: true) { _ in
            let count = left()
            if count == 0 { return NSApp.abortModal() }
            alert.informativeText = text(count)
        }
        RunLoop.main.add(timer, forMode: .modalPanel)
        defer { timer.invalidate() }
        NSApp.activate(ignoringOtherApps: true)
        return alert.runModal() != .alertSecondButtonReturn
    }
}
