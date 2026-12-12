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

    enum Action: Equatable { case release(G5State), keep, connect, resume }

    func action(state: G5State, both: Bool, retry: Bool, enabled: Bool) -> Action {
        if suspended { return .keep }
        // Hide an unapproved single-screen span, but keep polling an enabled pair: a second
        // monitor can disappear and return without a Mac display-change notification.
        if !enabled { return .release(both ? .disabled : .absent) }
        if !both { return .release(.waiting) }
        switch state {
        case .live, .connecting: return .keep
        case .paused: return .resume
        case .failed where !retry: return .keep
        default: return .connect
        }
    }
}

/// Split displays have no USB display heads. Only a matched ViewXpand dock can use dock control.
/// Exactly one operation owns the physical link, from the first probe through rollback.
@MainActor
final class G5Controller {
    var dockModel: DockModel? {
        if case .managed(let dock) = link { return dock.model }
        return nil
    }

    func monitorName(at index: Int) -> String {
        output?.names[swapped ? 1 - index : index] ?? "1080p display"
    }

    var onChange: (() -> Void)?
    private(set) var state: G5State = .absent {
        didSet {
            guard oldValue != state else { return }
            log.info("G5: \(String(describing: self.state), privacy: .public)")
            onChange?()
        }
    }
    private var link: SplitLink?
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
    private var discoveryRetries = 0
    private(set) var enabled = false
    private var swapped = false

    func setDisplayLinkBusy(_ busy: Bool) {
        guard busy != displayLinkBusy else { return }
        displayLinkBusy = busy
        if busy { operation?.cancel() }
        refresh()
    }

    func toggle() {
        guard let link else { return }
        enabled.toggle()
        link.setEnabled(enabled, in: .standard)
        if !enabled { operation?.cancel() }
        retry()
    }

    func swap() {
        guard state == .live, let link else { return }
        swapped.toggle()
        output?.swapped = swapped
        UserDefaults.standard.set(swapped, forKey: link.swapKey)
        onChange?()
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
            link = nil
            state = .absent
            return
        }
        discoveryRetries = 2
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
                } else if pendingRestore == nil && link != nil && enabled && !displayLinkBusy {
                    // Poll while connected, including when one monitor is missing.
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
        guard !displayLinkBusy, CGPreflightScreenCaptureAccess() else {
            await release(.absent)
            return
        }
        if let link, !link.connected || (output != nil && output?.validLayout != true) {
            await release(.absent)
            recheck = true
            return
        }
        if link == nil {
            guard let detected = G5Output.detect() else {
                // USB endpoints can appear several seconds after video, especially on Thunderbolt.
                // Retry discovery, never a failed mode change.
                if discoveryRetries > 0 {
                    discoveryRetries -= 1
                    schedule(.seconds(4))
                }
                return
            }
            probeFailed = false
            link = detected
            enabled = detected.enabled(in: .standard)
            swapped = UserDefaults.standard.bool(forKey: detected.swapKey)
        }
        guard let link else { return }
        if !enabled && (!link.isSpan || output != nil) {
            await release(.disabled)
            return
        }
        let resuming = state == .paused
        do {
            try await drive(link)
        } catch {
            if link.disableIfUserStopped(error, in: .standard) {
                enabled = false
                await release(.disabled)
                return
            }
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

    private func drive(_ link: SplitLink) async throws {
        let both: Bool
        do {
            both = try await link.hasPair()
            probeFailed = false
        } catch {
            // Allow one failed AUX read during training, not an unbounded retry of mode changes.
            if link.isSpan && !enabled && output == nil && probeFailed {
                await release(.absent)
                return
            }
            if probeFailed || Task.isCancelled { throw error }
            probeFailed = true
            recheck = true
            return
        }
        try Task.checkCancellation()
        let action = activity.action(state: state, both: both, retry: retryRequested, enabled: enabled)
        retryRequested = false
        switch action {
        case .keep: return
        case .release(let target):
            await release(target)
            return
        case .resume:
            guard let output else { throw G5Error("The two desktops are no longer available.") }
            state = .connecting
            try await link.verifySplit()
            try Task.checkCancellation()
            try await output.resume()
        case .connect:
            state = .connecting
            let next = G5Output(link: link, swapped: swapped)
            output = next
            next.onFailure = { [weak self, weak next] error in
                guard let self, self.output === next else { return }
                log.error("G5 capture stopped: \(error.localizedDescription, privacy: .public)")
                self.operation?.cancel()
                if link.disableIfUserStopped(error, in: .standard) {
                    self.enabled = false
                    self.state = .paused
                    next?.stop()
                } else {
                    next?.pause()
                    self.state = self.state == .live ? .paused : .failed(error.localizedDescription)
                }
                self.refresh()
            }
            try await next.connect()
        }
        try Task.checkCancellation()
        state = .live
    }

    private func release(_ next: G5State) async {
        guard let link, let output else {
            finishRelease(next)
            return
        }
        output.stop()
        await restore(to: next) {
            if case .managed(let dock) = link { try await dock.restore() }
            try output.restorePosition()
        }
    }

    func restore(to target: G5State, using apply: @escaping @MainActor () async throws -> Void) async {
        pendingRestore = (target, apply)
        await retryRestore()
        // One immediate retry for a transient error. Ambiguous routes also get a passive recheck.
        if pendingRestore != nil { recheck = true }
    }

    func retryRestore() async {
        guard let pendingRestore else { return }
        do {
            try await pendingRestore.apply()
        } catch {
            // Keep the original dock and position available to both Retry and synchronous quit.
            if error is ViewXpandDock.AmbiguousRoute {
                // Removing the other branch need not generate a Mac screen change. Only poll
                // registry identity until the original route is unique; don't retry dock writes.
                state = .failed(error.localizedDescription)
                if !quitting && !activity.suspended { schedule(.seconds(4)) }
            } else {
                log.error("G5 rollback: \(error.localizedDescription, privacy: .public)")
                state = .failed("Couldn’t restore the original display. \(error.localizedDescription)")
            }
            return
        }
        self.pendingRestore = nil
        finishRelease(pendingRestore.target)
    }

    private func finishRelease(_ next: G5State) {
        output = nil
        if next == .absent { link = nil }
        state = next
    }

    func stop(retry: (Error) -> Bool = { _ in false }) {
        guard !quitting else { return }
        quitting = true
        scheduled?.cancel()
        operation?.cancel()
        output?.stop()
        while true {
            do {
                if case .managed(let dock) = link { try dock.restoreAtQuit() }
                try output?.restorePosition()
                return
            } catch {
                log.error("G5 quit: \(error.localizedDescription, privacy: .public)")
                guard retry(error) else { return }
            }
        }
    }
}
