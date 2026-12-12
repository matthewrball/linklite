// SPDX-License-Identifier: GPL-2.0-or-later

import CDLLite
import Foundation
import IOKit

struct G5Error: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

// HP USB-C G5, board 0353, VMM5323 05.05.005 only. This is SST + ViewXpand, not an MST driver.
// Synaptics RC framing: fwupd/plugins/synaptics-mst. Display mode: kksimp/wd19-split,
// TinkeringDao/auxpane. The addresses and timing checks here are specific to HP's firmware.
final class G5Dock: @unchecked Sendable {
    let usbID: UInt64
    // Only this queue accesses the mutable state and the DCP services, including quit during a mode change.
    private let queue = DispatchQueue(label: "com.ball.linklite.g5")
    private var av: CFTypeRef?
    private var selected = false
    private var override: Data?
    private var closed = false

    init(usbID: UInt64) { self.usbID = usbID }

    // Require one physical G5, not merely an HP monitor or another Synaptics branch.
    static func connectedID() -> UInt64? {
        guard LLG5APIsAvailable(), let matching = IOServiceMatching("IOUSBHostDevice") as NSMutableDictionary? else {
            return nil
        }
        matching[kIOPropertyMatchKey] = ["idVendor": 0x03f0, "idProduct": 0x036b]
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator) == KERN_SUCCESS else { return nil }
        defer { IOObjectRelease(iterator) }
        let first = IOIteratorNext(iterator)
        guard first != 0 else { return nil }
        defer { IOObjectRelease(first) }
        let other = IOIteratorNext(iterator)
        if other != 0 {
            IOObjectRelease(other)
            return nil
        }
        var identifier: UInt64 = 0
        guard IORegistryEntryGetRegistryEntryID(first, &identifier) == KERN_SUCCESS else { return nil }
        return identifier
    }

    private func perform<T: Sendable>(_ operation: @Sendable @escaping () throws -> T) async throws -> T {
        try Task.checkCancellation()
        return try await withCheckedThrowingContinuation { continuation in
            queue.async { continuation.resume(with: Result(catching: operation)) }
        }
    }

    static func external(_ name: String, matching: ([String: Any]) -> Bool) throws -> io_service_t {
        var iterator: io_iterator_t = 0
        guard IOServiceGetMatchingServices(0, IOServiceMatching(name), &iterator) == KERN_SUCCESS else {
            throw G5Error("Cannot enumerate \(name).")
        }
        defer { IOObjectRelease(iterator) }
        var found: io_service_t = 0
        while case let service = IOIteratorNext(iterator), service != 0 {
            var props: Unmanaged<CFMutableDictionary>?
            guard IORegistryEntryCreateCFProperties(service, &props, nil, 0) == KERN_SUCCESS,
                let values = props?.takeRetainedValue() as? [String: Any],
                values["Location"] as? String == "External", matching(values)
            else {
                IOObjectRelease(service)
                continue
            }
            if found != 0 {
                IOObjectRelease(found)
                IOObjectRelease(service)
                throw G5Error("More than one external \(name) matches. No dock selected.")
            }
            found = service
        }
        guard found != 0 else { throw G5Error("Cannot find the G5's external \(name).") }
        return found
    }

    private func openAV() throws {
        let service = try Self.external("DCPAVServiceProxy") {
            $0["IOAVServiceUserInterfaceSupported"] as? Bool == true
        }
        defer { IOObjectRelease(service) }
        guard let av = IOAVServiceCreateWithService(nil, service) else { throw G5Error("Cannot open display service.") }
        self.av = av
    }

    private func edid() throws -> Data {
        var data: Unmanaged<CFData>?
        guard let av, IOAVServiceCopyEDID(av, &data) == 0, let data else {
            throw G5Error("Cannot read the display timing.")
        }
        return data.takeRetainedValue() as Data
    }

    // Require the same progressive CTA 1080p60 raster and sync pulses, not the same panel brand,
    // serial, dimensions, descriptor order or marketing name.
    private static func is1080p(_ block: Data) -> Bool {
        block.startIndex == 0 && block.count == 128 && block.reduce(0, &+) == 0
            && block.starts(with: [0, 255, 255, 255, 255, 255, 255, 0])
            && block[8] & 0x80 == 0 && (block[8] != 0 || block[9] != 0)
            && block[18] == 1 && (3...4).contains(block[19]) && block[20] & 0x80 != 0
            && block[24] & 2 != 0 && block[126] <= 1
            && block[54..<66].elementsEqual([2, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0])
            && block[69..<72].elementsEqual([0, 0, 0x1e])
    }

    static func panelName(_ block: Data) -> String {
        for offset in stride(from: 72, through: 108, by: 18) {
            guard block[offset..<(offset + 5)].elementsEqual([0, 0, 0, 252, 0]) else { continue }
            let name = block[(offset + 5)..<(offset + 18)].prefix { $0 != 10 && $0 != 0 }
            return MonitorLimits.displayName(String(decoding: name, as: UTF8.self), fallback: "1080p display")
        }
        return "1080p display"
    }

    // Host-only override. A monitor's physical size is not a timing; the G5 is the wide display.
    static func carrier(_ original: Data) throws -> Data {
        guard is1080p(original.prefix(128)), original.count == 128 * (1 + Int(original[126])) else {
            throw G5Error("Use monitors with a preferred resolution of 1920 × 1080 at 60 Hz.")
        }
        var timing = original
        // Dedicated HP dock identity, independent of the downstream manufacturer.
        timing.replaceSubrange(8..<12, with: [0x22, 0x0e, 0x53, 0x53])
        timing[21] = 106
        // 3840 active + 280 blanking, 1125 lines, 60 Hz = 278.10 MHz.
        timing.replaceSubrange(54..<72, with: [
            0xa2, 0x6c, 0, 0x18, 0xf1, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0, 30, 40, 0x41, 0, 0, 0x1e,
        ])
        timing.replaceSubrange(72..<90, with: [0, 0, 0, 253, 0, 50, 60, 30, 80, 28, 0, 10, 32, 32, 32, 32, 32, 32])
        timing.replaceSubrange(90..<108, with: [0, 0, 0, 252, 0] + Array("G5 Output\n   ".utf8))
        if original.count == 256 {
            guard original[128...].reduce(0, &+) == 0, original[128] == 2, original[129] == 3,
                (4...127).contains(original[130])
            else { throw G5Error("Unsupported display extension block.") }
            // CTA blocks vary in size and order. Only change an HDMI vendor block's TMDS limit.
            let end = 128 + Int(original[130])
            var offset = 132
            while offset < end {
                let header = original[offset]
                let size = Int(header & 31)
                guard offset + 1 + size <= end else { throw G5Error("Truncated display capability block.") }
                if header >> 5 == 3, size >= 7, original[(offset + 1)..<(offset + 4)].elementsEqual([3, 12, 0]) {
                    timing[offset + 7] = max(56, original[offset + 7])
                }
                offset += 1 + size
            }
            timing[255] = 0 &- timing[128..<255].reduce(0, &+)
        }
        // Preserve the serial descriptor when the original 1080p timing already exists in CTA.
        let fallback = original.count == 256 ? 128 + Int(original[130]) : 128
        if original.count == 128 || fallback + 18 > 255 || original[fallback..<(fallback + 18)] != original[54..<72]
            || !original[108..<113].elementsEqual([0, 0, 0, 255, 0]) {
            timing.replaceSubrange(108..<126, with: original[54..<72])
        }
        timing[127] = 0 &- timing[..<127].reduce(0, &+)
        return timing
    }

    static func compatiblePair(native: Data, first: Data, second: Data) -> Bool {
        first == native.prefix(128) && is1080p(first) && is1080p(second) && first != second
    }

    static func splitConfirmed(_ state: [UInt8]) -> Bool {
        // Two sinks, 3840 in, 1920 per output, offsets 0 and 1920, split on, 1080 lines.
        state.count == 18 && state[0..<6].elementsEqual([2, 0x62, 15, 0, 7, 128])
            && state[8..<14].elementsEqual([0, 0, 7, 128, 0, 1]) && state[15..<17].elementsEqual([4, 56])
    }

    // The second panel can disappear without macOS ever receiving a display change. Only read
    // the DP sink count here. A steady-state check must not open a remote-control session.
    func hasPair() async throws -> Bool {
        try await perform { try self.controller().read(0x200, 1) == [2] }
    }

    func activate() async throws -> [String] {
        try await perform { try self.selectTiming() }
    }

    private func selectTiming() throws -> [String] {
        guard !closed else { throw CancellationError() }
        try openAV()
        let current = try edid()
        var timing = Data()
        var names: [String] = []
        try withController { hub in
            guard try hub.read(0x200, 1) == [2] else { throw G5Error("Both G5 monitors must be on.") }
            // Read the physical timing too: a previous interrupted session may have left our override.
            guard current.count == 128 || current.count == 256 else { throw G5Error("Unsupported display data length.") }
            let native = Data(try hub.status(0x1600, current.count))
            timing = try Self.carrier(native)
            let first = Data(try hub.status(0x0bf2 + 0x14, 128))
            let second = Data(try hub.status(0x0ee4 + 0x14, 128))
            guard Self.compatiblePair(native: native, first: first, second: second) else {
                throw G5Error("Connect two distinct monitors that both prefer 1920 × 1080 at 60 Hz.")
            }
            names = [Self.panelName(first), Self.panelName(second)]
            let mode = try hub.status(0x1740, 4)
            if current == timing, mode == [2, 0, 0, 0] {
                selected = true
                override = timing
                return
            }
            guard current == native, try hub.status(0x1820, 6) == [2, 0x62, 7, 128, 7, 128],
                mode == [3, 0, 0, 0] || mode == [2, 0, 0, 0]
            else {
                throw G5Error("The G5 timing or display setting changed.")
            }
            // A powered dock can retain mode 2 across a Mac disconnect. Only undo a change we made.
            if mode[0] == 3 {
                selected = true
                try hub.setSplit(true)
            }
        }
        if override != nil { return names }
        guard Self.connectedID() == usbID, try edid() == current, let av,
            IOAVServiceSetVirtualEDIDMode(av, 1, timing as CFData) == 0
        else {
            throw G5Error("macOS rejected the temporary G5 timing.")
        }
        override = timing
        return names
    }

    func verifySplit() async throws {
        try await perform {
            guard try self.edid() == self.override else { throw G5Error("The G5 timing is no longer active.") }
            try self.withController { hub in
                guard try Self.splitConfirmed(hub.status(0x1820, 18)) else {
                    throw G5Error("The G5 did not confirm two distinct 1920 × 1080 outputs.")
                }
            }
        }
    }

    func restore() async throws {
        // Cleanup must run even when the originating setup task has been cancelled.
        try await withCheckedThrowingContinuation { continuation in
            queue.async { continuation.resume(with: Result { try self.restoreTiming() }) }
        }
    }

    func restoreAtQuit() throws {
        try queue.sync {
            // A task cancelled between its cancellation check and queue submission must not reselect the mode.
            closed = true
            try restoreTiming()
        }
    }

    private func restoreTiming() throws {
        guard selected || override != nil, Self.connectedID() == usbID else { return }
        if let override, let av {
            if try edid() == override {
                guard IOAVServiceSetVirtualEDIDMode(av, 0, nil) == 0 else {
                    throw G5Error("Can't restore the previous G5 timing.")
                }
                if selected { Thread.sleep(forTimeInterval: 1.2) }
            }
            self.override = nil
        }
        if selected, Self.connectedID() == usbID {
            try withController { try $0.setSplit(false) }
        }
        selected = false
        av = nil
    }

    private func controller() throws -> Controller {
        guard Self.connectedID() == usbID else { throw G5Error("The HP USB-C Dock G5 disconnected.") }
        let service = try Self.external("DCPDPDeviceProxy") {
            $0["BranchDeviceID"] as? String == "SYNAS#" && $0["BranchIEEEOUI"] as? Int == 0x24cc90
        }
        defer { IOObjectRelease(service) }
        guard let device = IODPDeviceCreateWithService(nil, service) else { throw G5Error("Cannot open DisplayPort.") }
        let hub = Controller(device: device)
        guard try hub.read(0x500, 13) == [0x90, 0xcc, 0x24, 0x53, 0x59, 0x4e, 0x41, 0x53, 0x23, 0x10, 5, 5, 5]
        else { throw G5Error("Unsupported G5 firmware. This feature requires VMM5323 05.05.005.") }
        return hub
    }

    private func withController(_ action: (Controller) throws -> Void) throws {
        let hub = try controller()
        guard try hub.read(0x4b1, 1) == [0] else { throw G5Error("The G5 controller is busy.") }
        try hub.open()
        do {
            guard try hub.status(0x1700, 16) == [0x20, 0, 0x87, 0x83, 0, 0, 0, 0, 0x21, 0x10, 0, 0, 0, 0, 3, 0x53]
            else {
                throw G5Error("Not the supported HP G5 board.")
            }
            try action(hub)
        } catch {
            try hub.close()
            throw error
        }
        try hub.close()
    }

    private struct Controller {
        let device: CFTypeRef
        func read(_ address: UInt32, _ size: Int) throws -> [UInt8] {
            var bytes = [UInt8](repeating: 0, count: size)
            guard IODPDeviceReadDPCD(device, address, &bytes, UInt32(size)) == 0 else {
                throw G5Error("DisplayPort read failed.")
            }
            return bytes
        }

        private func send(_ address: UInt32, _ bytes: [UInt8]) throws {
            guard IODPDeviceWriteDPCD(device, address, bytes, UInt32(bytes.count)) == 0 else {
                throw G5Error("DisplayPort control failed.")
            }
        }

        private func command(_ code: UInt8) throws {
            guard try read(0x4b2, 1)[0] & 128 == 0 else { throw G5Error("The G5 controller is busy.") }
            try send(0x4b2, [128 | code])
            let deadline = DispatchTime.now() + .seconds(3)
            repeat {
                let response = try read(0x4b2, 2)
                if response[0] & 128 == 0 {
                    guard response[1] == 0 else { throw G5Error("G5 command \(code) returned \(response[1]).") }
                    return
                }
                Thread.sleep(forTimeInterval: 0.005)
            } while DispatchTime.now() < deadline
            throw G5Error("The G5 controller timed out.")
        }

        func open() throws {
            try send(0x4c0, Array("PRIUS".utf8))
            try send(0x4bc, [0, 0, 0, 0])
            try send(0x4b8, [5, 0, 0, 0])
            try command(1)
        }
        func close() throws { try command(2) }

        func status(_ address: Int, _ count: Int) throws -> [UInt8] {
            var bytes = [UInt8]()
            bytes.reserveCapacity(count)
            for offset in stride(from: 0, to: count, by: 16) {
                let location = address + offset
                let size = min(count - offset, 16)
                try send(0x4bc, [UInt8(location & 255), UInt8(location >> 8), 0, 0])
                try send(0x4b8, [UInt8(size), 0, 0, 0])
                try command(0x31)
                bytes += try read(0x4c0, size)
            }
            return bytes
        }

        // No arbitrary memory writes: only the one volatile ViewXpand selector, never flash or HPD events.
        func setSplit(_ on: Bool) throws {
            let value: UInt8 = on ? 2 : 3
            let current = try status(0x1740, 4)
            if current == [value, 0, 0, 0] { return }
            guard current == [on ? 3 : 2, 0, 0, 0] else { throw G5Error("Unexpected G5 display setting.") }
            try send(0x4c0, [value])
            try send(0x4bc, [0x40, 0x17, 0, 0])
            try send(0x4b8, [1, 0, 0, 0])
            try command(0x21)
            guard try status(0x1740, 4) == [value, 0, 0, 0] else { throw G5Error("G5 mode didn't change.") }
        }
    }
}
