// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import LinkLiteCore
import os

private let log = Logger(subsystem: "com.ball.linklite", category: "g5")

enum G5State: Equatable {
    case absent, disabled, waiting, connecting, live, paused, failed(String)
}

/// Display power may return while the session is still locked. Neither notification alone
/// is permission to resume capture while the other condition still holds.
struct G5Activity {
    var asleep = false
    var locked = false
    var suspended: Bool { asleep || locked }

    enum Action: Equatable { case wait, keep, connect, resume }

    func action(state: G5State, both: Bool, retry: Bool) -> Action {
        if suspended { return .keep }
        if !both { return .wait }
        switch state {
        case .live, .connecting: return .keep
        case .paused: return .resume
        case .failed where !retry: return .keep
        default: return .connect
        }
    }
}

/// The G5 has no USB display heads. Only watch a plausible HP display, never scan other docks.
/// Exactly one operation owns the physical link, from the first probe through rollback.
@MainActor
final class G5Controller {
    private static let disabledKey = "DisableG5Extension"
    private static let swappedKey = "SwapG5Outputs"
    var onChange: (() -> Void)?
    private(set) var state: G5State = .absent {
        didSet {
            guard oldValue != state else { return }
            log.info("G5: \(String(describing: self.state), privacy: .public)")
            onChange?()
        }
    }
    private var dock: G5Dock?
    private var output: G5Output?
    private var pendingRestore: (target: G5State, apply: @MainActor () async throws -> Void)?
    private var operation: Task<Void, Never>?
    private var scheduled: Task<Void, Never>?
    private var displayLinkBusy = false
    private var activity = G5Activity()
    private var quitting = false
    private var retryRequested = false
    private var recheck = false
    private var probeFailed = false
    private(set) var enabled = !UserDefaults.standard.bool(forKey: disabledKey)
    private var swapped = UserDefaults.standard.bool(forKey: swappedKey)

    func setDisplayLinkBusy(_ busy: Bool) {
        guard busy != displayLinkBusy else { return }
        displayLinkBusy = busy
        if busy { operation?.cancel() }
        refresh()
    }

    func toggle() {
        enabled.toggle()
        UserDefaults.standard.set(!enabled, forKey: Self.disabledKey)
        if !enabled { operation?.cancel() }
        retry()
    }

    func swap() {
        guard state == .live else { return }
        swapped.toggle()
        output?.swapped = swapped
        UserDefaults.standard.set(swapped, forKey: Self.swappedKey)
    }

    func retry() {
        retryRequested = true
        refresh()
    }

    func setPower(on: Bool) {
        activity.asleep = !on
        updateActivity()
    }

    func setLocked(_ locked: Bool) {
        activity.locked = locked
        updateActivity()
    }

    private func updateActivity() {
        guard activity.suspended else {
            retry()
            return
        }
        scheduled?.cancel()
        operation?.cancel()
        // Keep the virtual IDs and their windows across lock and display sleep, but release captured frames.
        if state == .live {
            output?.pause()
            state = .paused
        }
    }

    func refresh() {
        guard !quitting, !activity.suspended else { return }
        if state == .live, let output, !output.validLayout {
            // An AppKit modal loop can defer our next Task until the user dismisses a dialog.
            // Remove the overlay AND the now-invisible desktops before that dialog can be stranded.
            operation?.cancel()
            state = .paused
            output.stop()
        }
        if operation != nil {
            recheck = true
            return
        }
        guard pendingRestore != nil || output != nil || G5Output.candidate else {
            scheduled?.cancel()
            dock = nil
            state = .absent
            return
        }
        schedule(.milliseconds(350))
    }

    private func schedule(_ delay: Delay) {
        scheduled?.cancel()
        scheduled = Task { [weak self] in
            do { try await delay.sleep() } catch { return }
            guard let self, !self.activity.suspended, !self.quitting else { return }
            self.operation = Task { await self.update() }
        }
    }

    private func update() async {
        defer {
            operation = nil
            if !quitting && !activity.suspended {
                if recheck {
                    recheck = false
                    refresh()
                } else if pendingRestore == nil && enabled && !displayLinkBusy && (output != nil || G5Output.candidate) {
                    // A panel plugged into a running G5 need not cause a Mac hotplug event.
                    schedule(.seconds(4))
                }
            }
        }
        guard !Task.isCancelled else { return }
        if pendingRestore != nil {
            // Never activate a new pair over an unfinished restore, even if the setting changed.
            await retryRestore()
            if pendingRestore == nil { recheck = true }
            return
        }
        guard !displayLinkBusy, CGPreflightScreenCaptureAccess(), let usbID = G5Dock.connectedID() else {
            await release(.absent)
            return
        }
        guard enabled else {
            await release(.disabled)
            return
        }
        if let dock, dock.usbID != usbID || (output != nil && output?.validLayout != true) {
            await release(.absent)
            recheck = true
            return
        }
        guard output != nil || G5Output.candidate else { return }
        let link = dock ?? G5Dock(usbID: usbID)
        dock = link
        let resuming = state == .paused
        do {
            try await drive(link)
        } catch {
            if Task.isCancelled && state == .paused { return }
            if resuming && !Task.isCancelled {
                // Wake may have reset the hub or invalidated the old display IDs. Start fresh once.
                recheck = true
                await release(.absent)
            } else if case .failed = state {
                await release(state)
            } else {
                await release(Task.isCancelled ? .absent : .failed(error.localizedDescription))
            }
        }
    }

    private func drive(_ link: G5Dock) async throws {
        let both: Bool
        do {
            both = try await link.hasPair()
            probeFailed = false
        } catch {
            // Allow one failed AUX read during training, not an unbounded retry of mode changes.
            if probeFailed || Task.isCancelled { throw error }
            probeFailed = true
            recheck = true
            return
        }
        try Task.checkCancellation()
        let action = activity.action(state: state, both: both, retry: retryRequested)
        retryRequested = false
        switch action {
        case .keep: return
        case .wait:
            await release(.waiting)
            return
        case .resume:
            guard let output else { throw G5Error("The G5 desktops are no longer available.") }
            state = .connecting
            try await link.verifySplit()
            try Task.checkCancellation()
            try await output.resume()
        case .connect:
            state = .connecting
            let next = G5Output(swapped: swapped)
            output = next
            next.onFailure = { [weak self, weak next] error in
                guard let self, self.output === next else { return }
                log.error("G5 capture stopped: \(error.localizedDescription, privacy: .public)")
                self.operation?.cancel()
                self.output?.pause()
                self.state = self.state == .live ? .paused : .failed(error.localizedDescription)
                self.refresh()
            }
            try await next.connect(to: link)
        }
        try Task.checkCancellation()
        state = .live
    }

    private func release(_ next: G5State) async {
        guard let dock, let output else {
            finishRelease(next)
            return
        }
        output.stop()
        await restore(to: next) {
            try await dock.restore()
            if dock.usbID == G5Dock.connectedID() { try output.restorePosition() }
        }
    }

    func restore(to target: G5State, using apply: @escaping @MainActor () async throws -> Void) async {
        pendingRestore = (target, apply)
        await retryRestore()
        // One automatic retry for a transient error. After that wait for Retry, wake, or a screen change.
        if pendingRestore != nil { recheck = true }
    }

    func retryRestore() async {
        guard let pendingRestore else { return }
        do {
            try await pendingRestore.apply()
        } catch {
            // Keep the original dock and position available to both Retry and synchronous quit.
            log.error("G5 rollback: \(error.localizedDescription, privacy: .public)")
            state = .failed("Couldn’t restore the original display. \(error.localizedDescription)")
            return
        }
        self.pendingRestore = nil
        finishRelease(pendingRestore.target)
    }

    private func finishRelease(_ next: G5State) {
        output = nil
        state = next
        // After failure, remember which USB connection failed until retry or reconnect.
        if case .failed = next { return }
        dock = nil
    }

    func stop() {
        guard !quitting else { return }
        quitting = true
        scheduled?.cancel()
        operation?.cancel()
        output?.stop()
        do {
            try dock?.restoreAtQuit()
            if let dock, dock.usbID == G5Dock.connectedID() { try output?.restorePosition() }
        } catch {
            log.error("G5 quit: \(error.localizedDescription, privacy: .public)")
        }
    }
}
