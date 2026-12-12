// SPDX-License-Identifier: GPL-2.0-or-later

// Identity and geometry are separate gates. Never infer a writable profile from a USB ID,
// sink count, display name or wide resolution alone. See fwupd's synaptics-mst and dell-dock
// device IDs, kksimp/wd19-split (WD19) and TinkeringDao/auxpane (40AN).
enum DockModel: String, CaseIterable, Sendable {
    case hpG5 = "G5"
    case wd19 = "WD19"
    case thinkPad = "40AN"

    var title: String {
        switch self {
        case .hpG5: "HP USB-C Dock G5"
        case .wd19: "Dell WD19"
        case .thinkPad: "Lenovo ThinkPad 40AN"
        }
    }

    var usbVendor: Int {
        switch self {
        case .hpG5: 0x03f0
        case .wd19: 0x413c
        case .thinkPad: 0x17ef
        }
    }

    var usbProducts: [Int] {
        switch self {
        case .hpG5: [0x036b]
        case .wd19: [0xb06e]
        // The 40AN can expose the dock endpoint or either revision of its USB audio device.
        case .thinkPad: [0x3082, 0x3083, 0x30cf]
        }
    }

    var branchName: String {
        switch self {
        case .hpG5: "SYNAS#"
        case .wd19: "SYNAS1"
        case .thinkPad: "SYNAS\""
        }
    }

    // DPCD 0x500: Synaptics OUI, six-byte branch ID (ends in chip ID), HW revision and
    // three firmware bytes. AUX build numbers are decimal, not the Dell EC's BCD strings.
    func acceptsBranch(_ bytes: [UInt8]) -> Bool {
        guard bytes.count == 13, bytes.starts(with: [0x90, 0xcc, 0x24]),
            bytes[3..<9].elementsEqual(branchName.utf8) else { return false }
        let firmware = bytes[10...]
        switch self {
        case .hpG5: return bytes[9] == 0x10 && firmware.elementsEqual([5, 5, 5])
        case .wd19: return firmware.elementsEqual([5, 6, 3]) || firmware.elementsEqual([5, 3, 10])
        case .thinkPad: return firmware.elementsEqual([5, 7, 1])
        }
    }

    // 0x1700 configuration signature and the big-endian customer/board ID at 0x170e.
    func acceptsBoard(_ bytes: [UInt8]) -> Bool {
        guard bytes.count == 16 else { return false }
        switch self {
        case .hpG5: return bytes == [0x20, 0, 0x87, 0x83, 0, 0, 0, 0, 0x21, 0x10, 0, 0, 0, 0, 3, 0x53]
        case .wd19: return bytes.starts(with: [0x20, 0, 0x83, 0x83]) && bytes[14...].elementsEqual([1, 3])
        case .thinkPad: return bytes.starts(with: [0x20, 0, 0x87, 0x83]) && bytes[14...].elementsEqual([2, 0x53])
        }
    }

    // 0x1820: high nibble = connected outputs, low nibble = count. G5 uses TX1/TX2;
    // require TX0/TX2 on the other two boards. Never assume every port pairing works.
    private func hasPorts(_ state: [UInt8]) -> Bool {
        state.count == 18 && (self == .hpG5 ? state[0] == 2 && state[1] == 0x62 : state[1] == 0x52)
            && state[4..<6].elementsEqual([7, 128])
    }

    func mirrorReady(_ state: [UInt8]) -> Bool {
        // The G5 also supplies individual 1080p60 EDIDs. Otherwise require the active line count.
        hasPorts(state) && state[2..<4].elementsEqual([7, 128])
            && (self == .hpG5 || state[15..<17].elementsEqual([4, 56]))
    }

    func splitConfirmed(_ state: [UInt8]) -> Bool {
        let left = self == .hpG5 ? 8 : 6
        return hasPorts(state) && state[2..<4].elementsEqual([15, 0]) && state[left] == 0 && state[left + 1] == 0
            && state[10..<14].elementsEqual([7, 128, 0, 1]) && state[15..<17].elementsEqual([4, 56])
    }

    // Keep the original G5 identity for saved arrangements. Use LinkLite's virtual vendor
    // and separate product numbers on the other two carriers, not the attached monitor's ID.
    var outputVendor: UInt32 { self == .hpG5 ? 0x220e : 0x4c4c }
    var outputProduct: UInt32 {
        switch self {
        case .hpG5: 0x5353
        case .wd19: 0x5331
        case .thinkPad: 0x5322
        }
    }
}

// Only the low nibble at 0x1740 is a mode. Preserve the actual surrounding configuration,
// including the WD19 port map. A mode already selected by someone else is never ours to undo.
struct SplitSelection {
    let original: [UInt8]
    let active: [UInt8]
    var needsChange: Bool { original != active }

    init(model: DockModel, bytes: [UInt8]) throws {
        guard bytes.count == 4, [2, 3].contains(bytes[0] & 15),
            model != .hpG5 || bytes == [3, 0, 0, 0] || bytes == [2, 0, 0, 0]
        else { throw G5Error("The dock has an unsupported display setting.") }
        original = bytes
        var next = bytes
        next[0] = (bytes[0] & 0xf0) | 2
        active = next
    }

    func change(from current: [UInt8], restoring: Bool) throws -> UInt8? {
        if restoring && current == original { return nil }
        guard current == (restoring ? active : original) else {
            throw G5Error("The dock’s display settings changed. Check the dock before retrying.")
        }
        guard needsChange else { return nil }
        return restoring ? original[0] : active[0]
    }
}
