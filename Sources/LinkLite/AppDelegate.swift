// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import CDLLite
import LinkLiteRotation
import os
import ServiceManagement

private let log = Logger(subsystem: "com.ball.linklite", category: "app")

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let host = DisplayHost()
    private let g5 = G5Controller()
    private let updates = UpdateManager()
    private var statusItem: NSStatusItem?
    private let model = PanelModel()
    private lazy var panel = StatusPanelController(model: model)
    private var workspaceObservers: [NSObjectProtocol] = []

    func applicationDidFinishLaunching(_ notification: Notification) {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let image = NSImage(systemSymbolName: "display.2", accessibilityDescription: "LinkLite") {
            image.isTemplate = true
            item.button?.image = image
        } else {
            item.button?.title = "DL"
        }
        item.button?.toolTip = "LinkLite"
        item.button?.target = self
        item.button?.action = #selector(togglePanel)
        statusItem = item

        if #available(macOS 13.0, *) {
            model.toggleOpenAtLogin = { [weak self] in self?.toggleOpenAtLogin() }
        }
        model.toggleG5 = { [weak self] in self?.g5.toggle() }
        model.swapG5 = { [weak self] in self?.g5.swap() }
        model.retryG5 = { [weak self] in self?.g5.retry() }
        model.toggleAutomaticUpdates = { [weak self] in self?.toggleAutomaticUpdates() }
        model.checkForUpdates = { [weak self] in self?.checkForUpdates() }
        model.openScreenRecordingSettings = { [weak self] in self?.openScreenRecordingSettings() }
        model.quit = { [weak self] in self?.quit() }
        model.setOrientation = { [weak self] head, orientation in self?.host.setOrientation(orientation, forHead: head) }
        panel.onShow = { [weak self] in
            self?.host.refreshScreenRecordingAccess()
            self?.g5.refresh()
            self?.refreshPanel()
        }

        observeSleepAndWake()
        g5.onChange = { [weak self] in self?.refreshPanel() }
        host.onChange = { [weak self] in
            guard let self else { return }
            self.g5.setDisplayLinkBusy(self.host.engineState == DLL_STATE_ENGAGED || !self.host.heads.isEmpty)
            self.refreshPanel()
        }
        host.start()
        g5.refresh()
        refreshPanel()
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        g5.refresh()
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        g5.stop { error in
            let alert = NSAlert()
            alert.messageText = "LinkLite couldn’t restore your displays"
            alert.informativeText = "\(error.localizedDescription)\n\nIf you quit now, you may need to reset the layout in Displays or turn the dock off and on."
            alert.addButton(withTitle: "Retry")
            alert.addButton(withTitle: "Quit Anyway")
            sender.activate(ignoringOtherApps: true)
            return alert.runModal() == .alertFirstButtonReturn
        }
        return .terminateNow
    }

    func applicationWillTerminate(_ notification: Notification) {
        g5.stop()
        host.stop()
    }

    // MARK: Sleep and wake

    private func observeSleepAndWake() {
        let center = NSWorkspace.shared.notificationCenter
        let power: [(Notification.Name, Bool)] = [
            (NSWorkspace.screensDidSleepNotification, false),
            (NSWorkspace.willSleepNotification, false),
            (NSWorkspace.screensDidWakeNotification, true),
            (NSWorkspace.didWakeNotification, true)
        ]
        for (name, on) in power {
            workspaceObservers.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated {
                    log.info("\(name.rawValue, privacy: .public): display power \(on ? "on" : "off")")
                    self?.host.setDisplayPower(on: on)
                    if on { self?.host.resumeCapture() }
                    self?.g5.setPower(on: on)
                }
            })
        }
        // The user returns from System Settings after granting Screen Recording: check again, without prompting.
        workspaceObservers.append(NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.host.refreshScreenRecordingAccess()
                self?.g5.refresh()
            }
        })
        // Locking the screen stops every ScreenCaptureKit stream; restart them as soon as the
        // user is back, rather than waiting for the next scheduled retry.
        workspaceObservers.append(center.addObserver(
            forName: NSWorkspace.sessionDidBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.host.resumeCapture()
                self?.g5.setLocked(false)
            }
        })
        workspaceObservers.append(DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.g5.setLocked(true) }
        })
        workspaceObservers.append(DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("com.apple.screenIsUnlocked"), object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                log.info("Screen unlocked")
                self?.host.resumeCapture()
                self?.g5.setLocked(false)
            }
        })
    }

    // MARK: Panel

    @objc private func togglePanel() {
        guard let button = statusItem?.button else { return }
        panel.toggle(from: button)
    }

    private func refreshPanel() {
        let showG5 = !host.screenRecordingDenied && host.engineState != DLL_STATE_ENGAGED && host.heads.isEmpty
        model.g5 = showG5 ? g5.state : .absent
        model.g5Enabled = g5.enabled
        model.splitDock = g5.dockModel
        if host.screenRecordingDenied {
            model.status = .needsPermission
        } else if model.g5 != .absent {
            model.status = .g5
        } else {
            switch host.engineState {
            case DLL_STATE_ENGAGED: model.status = .connected
            case DLL_STATE_RETRYING: model.status = .retrying
            case DLL_STATE_SEARCHING: model.status = .searching
            default: model.status = .starting
            }
        }
        model.message = host.engineMessage
        model.stopProblem = host.stopProblem
        if model.g5 == .live {
            model.monitors = ["Left", "Right"].enumerated().map { index, side in
                PanelModel.Monitor(id: UInt8(index), name: "\(g5.monitorName(at: index)) · \(side)", detail: "1920 × 1080 · 60 Hz",
                                   problem: nil, capturing: true, isLive: true)
            }
        } else {
            model.monitors = host.heads.values
                .sorted { $0.monitor.head < $1.monitor.head }
                .map { head in
                    let monitor = head.monitor
                    return PanelModel.Monitor(
                        id: monitor.head,
                        name: monitor.name,
                        detail: "\(monitor.width) × \(monitor.height) · \(monitor.effectiveRefreshHz) Hz",
                        problem: head.problem,
                        waiting: head.waitingForIdentity,
                        capturing: head.captureRunning,
                        orientation: head.orientation,
                        rotationScope: host.rotationScope(forHead: monitor.head) ?? .followsMonitor,
                        isLive: head.hasUsableFrame
                    )
                }
        }
        if #available(macOS 13.0, *) {
            let login = SMAppService.mainApp.status
            model.openAtLogin = login == .enabled
            model.loginNeedsApproval = login == .requiresApproval
        }
        model.updatesAvailable = updates.isAvailable
        model.automaticUpdates = updates.automaticallyDownloadsUpdates
        model.canCheckForUpdates = updates.canCheckForUpdates
    }

    private func openScreenRecordingSettings() {
        panel.hide()
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
            NSWorkspace.shared.open(url)
        }
    }

    @available(macOS 13.0, *)
    private func toggleOpenAtLogin() {
        let service = SMAppService.mainApp
        do {
            switch service.status {
            case .enabled:
                try service.unregister()
            case .requiresApproval:
                SMAppService.openSystemSettingsLoginItems()
            default:
                try service.register()
            }
        } catch {
            log.error("Open at Login: \(error.localizedDescription, privacy: .public)")
            let alert = NSAlert(error: error)
            alert.messageText = "Could not change Open at Login"
            alert.runModal()
        }
        refreshPanel()
    }

    private func checkForUpdates() {
        panel.hide()
        updates.checkForUpdates()
    }

    private func toggleAutomaticUpdates() {
        updates.setAutomaticallyDownloadsUpdates(!updates.automaticallyDownloadsUpdates)
        refreshPanel()
    }

    private func quit() {
        NSApp.terminate(nil)
    }
}
