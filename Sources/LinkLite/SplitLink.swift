// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import CDLLite
import IOKit

// Only the G5 case has access to a vendor controller. Other hubs must offer the
// combined timing themselves. A two-sink branch alone does not prove a split.
enum SplitLink: Sendable {
    case g5(G5Dock)
    case span(display: CGDirectDisplayID, uuid: String, branch: UInt64)

    var isSpan: Bool {
        if case .span = self { return true }
        return false
    }

    var enableKey: String {
        switch self {
        case .g5: return "DisableG5Extension"
        case .span(_, let uuid, _): return "ExtendSpan.\(uuid)"
        }
    }

    var swapKey: String {
        switch self {
        case .g5: return "SwapG5Outputs"
        case .span(_, let uuid, _): return "SwapSpan.\(uuid)"
        }
    }

    func enabled(in defaults: UserDefaults) -> Bool {
        isSpan ? defaults.bool(forKey: enableKey) : !defaults.bool(forKey: enableKey)
    }

    static func uuid(_ id: CGDirectDisplayID) -> String? {
        guard let value = CGDisplayCreateUUIDFromDisplayID(id)?.takeRetainedValue() else { return nil }
        return CFUUIDCreateString(nil, value) as String
    }

    var connected: Bool {
        switch self {
        case .g5(let dock): return dock.usbID == G5Dock.connectedID()
        case .span(let id, let uuid, let branch):
            return CGDisplayIsOnline(id) != 0 && Self.uuid(id) == uuid && Self.branchID() == branch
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

    // Refuse ambiguous routes. Bind the standard SINK_COUNT read to this exact IORegistry service.
    static func branchID() -> UInt64? {
        guard LLDPReadAvailable(), let service = try? G5Dock.external("DCPDPDeviceProxy", matching: { props in
            (props["BranchIEEEOUI"] as? Int ?? 0) != 0 && (props["BranchDeviceID"] as? String)?.isEmpty == false
        }) else { return nil }
        defer { IOObjectRelease(service) }
        var id: UInt64 = 0
        guard IORegistryEntryGetRegistryEntryID(service, &id) == KERN_SUCCESS else { return nil }
        return id
    }

    static func twoSinks(_ value: UInt8) -> Bool {
        // DP SINK_COUNT: bit 6 is CP_READY, bit 7 is the high count bit.
        value & 0xbf == 2
    }

    func hasPair() async throws -> Bool {
        switch self {
        case .g5(let dock): return try await dock.hasPair()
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
        case .g5(let dock): try await dock.verifySplit()
        case .span:
            guard try await hasPair(), connected else { throw G5Error("The two-monitor connection changed.") }
        }
    }
}
