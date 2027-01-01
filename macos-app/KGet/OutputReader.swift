//
//  OutputReader.swift
//  KGet
//

import Foundation

/// Reads one pipe of a kget process and takes its lines apart, off the main
/// queue: most of what a program could write there is not for the app.
final class OutputReader {
    /// What the main queue has to do.
    struct Output {
        var events: [KEvent] = []
        /// Fallback error text: the last `Error:` line printed by kget.
        var error: String?
        var isEmpty: Bool { events.isEmpty && error == nil }
    }

    let handle: FileHandle
    private let pipe: Pipe // closes the handle when it goes
    private let isStderr: Bool
    private let lock = NSLock()
    private var rest = Data() // a line whose end did not come yet

    init(_ pipe: Pipe, isStderr: Bool) {
        self.pipe = pipe
        self.isStderr = isStderr
        handle = pipe.fileHandleForReading
        // The last read must not wait for a program that kget left running.
        let fd = handle.fileDescriptor
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
    }

    /// Calls `send` with what is in the pipe now, one call at a time, so what
    /// it sends on stays in order. `isLast`: the process ended, and its last
    /// line may have no end.
    func read(isLast: Bool, send: (_ output: Output, _ isClosed: Bool) -> Void) {
        lock.lock()
        defer { lock.unlock() }
        let (data, isClosed) = Self.waiting(in: handle.fileDescriptor)
        send(lines(data, isLast: isLast), isClosed)
    }

    /// What is in the pipe at the start, and no more: a program may write
    /// without an end. Does not wait.
    static func waiting(in fd: Int32) -> (data: Data, isClosed: Bool) {
        var waiting: Int32 = 0
        _ = ioctl(fd, 0x4004_667F, &waiting) // FIONREAD, a macro Swift does not import
        var data = Data(), bytes = [UInt8](repeating: 0, count: max(Int(waiting), 1))
        while data.count < bytes.count {
            let count = Darwin.read(fd, &bytes, bytes.count - data.count)
            if count > 0 { data.append(contentsOf: bytes[..<count]); continue }
            if count < 0 && errno == EINTR { continue }
            return (data, count == 0)
        }
        return (data, false)
    }

    private func lines(_ data: Data, isLast: Bool) -> Output {
        var output = Output()
        rest.append(data)
        guard isLast || data.contains(0x0A) else { return output }
        var lines = rest.split(separator: 0x0A, omittingEmptySubsequences: false)
        rest = isLast ? Data() : Data(lines.removeLast())
        for line in lines {
            guard let line = String(data: line, encoding: .utf8) else { continue }
            if !isStderr {
                if let event = KEvent(line: line) { output.events.append(event) }
            } else if case let text = line.trimmingCharacters(in: .whitespacesAndNewlines), text.hasPrefix("Error:") {
                output.error = text.dropFirst("Error:".count).trimmingCharacters(in: .whitespaces)
            }
        }
        return output
    }
}
