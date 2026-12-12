// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import CDLLite
import IOKit
import ScreenCaptureKit

// Only matched boards can select a temporary split. Other hubs must supply the
// wide mode themselves and get explicit consent for this exact display UUID.
enum SplitLink: Sendable {
    case managed(ViewXpandDock)
    case span(display: CGDirectDisplayID, uuid: String, branch: UInt64)

    var isSpan: Bool {
        if case .span = self { return true }
        return false
    }

    var enableKey: String {
        switch self {
        case .managed(let dock): return "Disable\(dock.model.rawValue)Extension"
        case .span(_, let uuid, _): return "ExtendSpan.\(uuid)"
        }
    }

    var swapKey: String {
        switch self {
        case .managed(let dock): return "Swap\(dock.model.rawValue)Outputs"
        case .span(_, let uuid, _): return "SwapSpan.\(uuid)"
        }
    }

    func enabled(in defaults: UserDefaults) -> Bool {
        isSpan ? defaults.bool(forKey: enableKey) : !defaults.bool(forKey: enableKey)
    }

    func setEnabled(_ enabled: Bool, in defaults: UserDefaults) {
        defaults.set(isSpan ? enabled : !enabled, forKey: enableKey)
    }

    // Stop Sharing can leave the system-wide permission intact. A wake, poll or relaunch
    // must not turn this pair back on until the user enables it in the menu.
    func disableIfUserStopped(_ error: Error, in defaults: UserDefaults) -> Bool {
        let reason = error as NSError
        guard reason.domain == SCStreamErrorDomain,
            reason.code == SCStreamError.Code.userStopped.rawValue ||
            reason.code == SCStreamError.Code.userDeclined.rawValue else { return false }
        setEnabled(false, in: defaults)
        return true
    }

    static func uuid(_ id: CGDirectDisplayID) -> String? {
        guard let value = CGDisplayCreateUUIDFromDisplayID(id)?.takeRetainedValue() else { return nil }
        return CFUUIDCreateString(nil, value) as String
    }

    var connected: Bool {
        switch self {
        case .managed(let dock): return dock.connected
        case .span(let id, let uuid, let branch):
            return CGDisplayIsOnline(id) != 0 && Self.uuid(id) == uuid && Self.branch()?.id == branch
        }
    }

    // A span changes only the pinned Mac display. A second DP branch blocks new probes,
    // but doesn't prevent restoring that display's own mode and position.
    func canRestorePosition(display: CGDirectDisplayID, uuid: String) -> Bool {
        switch self {
        case .managed(let dock): return dock.connected
        case .span(let id, let original, _): return id == display && original == uuid
        }
    }

    static func acceptsMode(width: Int, height: Int, pixelsWide: Int, pixelsHigh: Int, hz: Double, flags: UInt32) -> Bool {
        width == 3840 && height == 1080 && pixelsWide == width && pixelsHigh == height && hz == 60
            && flags & UInt32(kDisplayModeInterlacedFlag | kDisplayModeStretchedFlag) == 0
    }

    static func wide(_ mode: CGDisplayMode) -> Bool {
        mode.isUsableForDesktopGUI() && acceptsMode(width: mode.width, height: mode.height,
            pixelsWide: mode.pixelWidth, pixelsHigh: mode.pixelHeight, hz: mode.refreshRate, flags: mode.ioFlags)
    }

    static func wideMode(_ id: CGDirectDisplayID) -> CGDisplayMode? {
        if let current = CGDisplayCopyDisplayMode(id), wide(current) { return current }
        let options = [kCGDisplayShowDuplicateLowResolutionModes: true] as CFDictionary
        return (CGDisplayCopyAllDisplayModes(id, options) as? [CGDisplayMode])?.first(where: wide)
    }

    // Refuse ambiguous routes before filtering by model. Both paths bind all reads to this service.
    static func branch() -> (id: UInt64, model: DockModel?)? {
        var model: DockModel?
        guard LLDPReadAvailable(), let service = try? ViewXpandDock.external("DCPDPDeviceProxy", matching: { props in
            guard let oui = props["BranchIEEEOUI"] as? Int, oui != 0,
                let name = props["BranchDeviceID"] as? String, !name.isEmpty else { return false }
            if oui == 0x24cc90 { model = DockModel.allCases.first { $0.branchName == name } }
            return true
        }) else { return nil }
        defer { IOObjectRelease(service) }
        var id: UInt64 = 0
        guard IORegistryEntryGetRegistryEntryID(service, &id) == KERN_SUCCESS else { return nil }
        return (id, model)
    }

    static func twoSinks(_ value: UInt8) -> Bool {
        // DP SINK_COUNT: bit 6 is CP_READY, bit 7 is the high count bit.
        value & 0xbf == 2
    }

    func hasPair() async throws -> Bool {
        switch self {
        case .managed(let dock): return try await dock.hasPair()
        case .span(_, _, let branch):
            return try await Task.detached(priority: .utility) {
                guard LLDPReadAvailable(), let match = IORegistryEntryIDMatching(branch) else { return false }
                let service = IOServiceGetMatchingService(kIOMainPortDefault, match)
                guard service != 0 else { return false }
                defer { IOObjectRelease(service) }
                var count: UInt8 = 0
                guard let device = IODPDeviceCreateWithService(nil, service),
                    IODPDeviceReadDPCD(device, 0x200, &count, 1) == KERN_SUCCESS
                else { throw G5Error("Can’t check how many monitors are connected.") }
                return Self.twoSinks(count)
            }.value
        }
    }

    func verifySplit() async throws {
        switch self {
        case .managed(let dock): try await dock.verifySplit()
        case .span:
            guard try await hasPair(), connected else { throw G5Error("The two-monitor connection changed.") }
        }
    }
}
