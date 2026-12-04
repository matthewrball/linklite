// SPDX-License-Identifier: GPL-2.0-or-later

/// A span of time, kept in whole milliseconds. Used for timers, retries and deadlines instead of Swift's `Duration`,
/// which needs macOS 13: the app still runs on macOS 12.
public struct Delay: Hashable, Comparable, Sendable, CustomStringConvertible {
    public let milliseconds: Int64

    private init(milliseconds: Int64) {
        self.milliseconds = milliseconds
    }

    public static let zero = Delay(milliseconds: 0)

    public static func seconds(_ seconds: Int) -> Delay {
        Delay(milliseconds: Int64(seconds) * 1000)
    }

    public static func milliseconds(_ milliseconds: Int) -> Delay {
        Delay(milliseconds: Int64(milliseconds))
    }

    /// The whole seconds in this delay, rounded down.
    public var wholeSeconds: Int64 { milliseconds / 1000 }

    public var description: String {
        milliseconds % 1000 == 0 ? "\(wholeSeconds) s" : "\(milliseconds) ms"
    }

    public static func + (lhs: Delay, rhs: Delay) -> Delay {
        Delay(milliseconds: lhs.milliseconds + rhs.milliseconds)
    }

    public static func < (lhs: Delay, rhs: Delay) -> Bool {
        lhs.milliseconds < rhs.milliseconds
    }

    /// Suspends the current task for this long. Throws `CancellationError` at once if the task is cancelled.
    public func sleep() async throws {
        try await Task.sleep(nanoseconds: UInt64(max(milliseconds, 0)) * 1_000_000)
    }
}
