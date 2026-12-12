// SPDX-License-Identifier: GPL-2.0-or-later

import CDLLite
import Foundation
import IOKit

struct G5Error: LocalizedError {
    let errorDescription: String?
    init(_ message: String) { errorDescription = message }
}

// One SST stream, not an MST driver. Use the DP AUX channel on all three models. Keep the
// Mac timing override local: no USB bus unlocks, firmware event injection or HPD writes.
final class ViewXpandDock: @unchecked Sendable {
    let model: DockModel
    private let usbID: UInt64
    private let branch: UInt64
    // Only this queue accesses the mutable state and the DCP services, including quit during a mode change.
    private let queue = DispatchQueue(label: "com.ball.linklite.g5")
    private var av: CFTypeRef?
    private var selected: SplitSelection?
    private var override: Data?
    private var session = ControlSession()
    private var closed = false

    init(model: DockModel, usbID: UInt64, branch: UInt64) {
        self.model = model
        self.usbID = usbID
        self.branch = branch
    }

    private static func present(_ id: UInt64) -> Bool {
        guard let match = IORegistryEntryIDMatching(id) else { return false }
        let service = IOServiceGetMatchingService(kIOMainPortDefault, match)
        guard service != 0 else { return false }
        IOObjectRelease(service)
        return true
    }

    private func matches(_ route: (id: UInt64, model: DockModel?)?) -> Bool {
        route?.id == branch && route?.model == model
    }

    var connected: Bool {
        // A second endpoint can enumerate later on the 40AN. Never rebind a live session.
        matches(SplitLink.branch()) && Self.present(usbID)
    }

    struct AmbiguousRoute: LocalizedError {
        var errorDescription: String? { "Waiting for the original dock to be the only DisplayPort connection." }
    }

    // A failed unique-branch lookup does not mean our dock left. Forget ownership only
    // when its pinned USB endpoint or DP service is actually gone.
    func canRestore(route: (id: UInt64, model: DockModel?)?, present: (UInt64) -> Bool) throws -> Bool {
        guard present(usbID), present(branch) else { return false }
        guard matches(route) else { throw AmbiguousRoute() }
        return true
    }

    // Bind to a single USB endpoint for the life of this session.
    static func connectedID(for model: DockModel) -> UInt64? {
        guard LLG5APIsAvailable() else { return nil }
        for product in model.usbProducts {
            guard let matching = IOServiceMatching("IOUSBHostDevice") as NSMutableDictionary? else { return nil }
            matching[kIOPropertyMatchKey] = ["idVendor": model.usbVendor, "idProduct": product]
            var iterator: io_iterator_t = 0
            guard IOServiceGetMatchingServices(kIOMainPortDefault, matching, &iterator) == KERN_SUCCESS else { return nil }
            defer { IOObjectRelease(iterator) }
            let first = IOIteratorNext(iterator)
            guard first != 0 else { continue }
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
        return nil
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
        guard found != 0 else { throw G5Error("Cannot find the dock’s external \(name).") }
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

    // Host-only override. The dock, not either downstream panel, receives the wide signal.
    static func carrier(_ original: Data, model: DockModel) throws -> Data {
        guard is1080p(original.prefix(128)), original.count == 128 * (1 + Int(original[126])) else {
            throw G5Error("Use monitors with a preferred resolution of 1920 × 1080 at 60 Hz.")
        }
        var timing = original
        timing.replaceSubrange(8..<12, with: [
            UInt8(model.outputVendor >> 8), UInt8(model.outputVendor & 255),
            UInt8(model.outputProduct & 255), UInt8(model.outputProduct >> 8),
        ])
        timing[21] = 106
        // 3840 active + 280 blanking, 1125 lines, 60 Hz = 278.10 MHz.
        timing.replaceSubrange(54..<72, with: [
            0xa2, 0x6c, 0, 0x18, 0xf1, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0, 30, 40, 0x41, 0, 0, 0x1e,
        ])
        timing.replaceSubrange(72..<90, with: [0, 0, 0, 253, 0, 50, 60, 30, 80, 28, 0, 10, 32, 32, 32, 32, 32, 32])
        let name = "\(model.rawValue) Output\n".padding(toLength: 13, withPad: " ", startingAt: 0)
        timing.replaceSubrange(90..<108, with: [0, 0, 0, 252, 0] + name.utf8)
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

    // A steady-state check must not open a remote-control session.
    func hasPair() async throws -> Bool {
        try await perform { try self.controller().hasPair() }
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
            guard try hub.hasPair() else { throw G5Error("Both monitors must be on.") }
            guard current.count == 128 || current.count == 256 else { throw G5Error("Unsupported display data length.") }
            let native = Data(try hub.status(0x1600, current.count))
            timing = try Self.carrier(native, model: model)
            if model == .hpG5 {
                // Only this board has verified per-port EDID locations.
                let first = Data(try hub.status(0x0bf2 + 0x14, 128))
                let second = Data(try hub.status(0x0ee4 + 0x14, 128))
                guard Self.compatiblePair(native: native, first: first, second: second) else {
                    throw G5Error("Connect two distinct monitors that both prefer 1920 × 1080 at 60 Hz.")
                }
                names = [Self.panelName(first), Self.panelName(second)]
            } else {
                names = ["1080p display", "1080p display"]
            }
            let selection = try SplitSelection(model: model, bytes: hub.status(0x1740, 4))
            let ports = try hub.status(0x1820, 18)
            if current == timing, !selection.needsChange, model.splitConfirmed(ports) {
                override = timing
                return
            }
            guard current == native, model.mirrorReady(ports), connected, try edid() == current, try hub.hasPair()
            else { throw G5Error("Check that both dock monitors are using 1920 × 1080 at 60 Hz.") }
            if selection.needsChange {
                try hub.setSplit(selection, restoring: false) { selected = selection }
            }
        }
        if override != nil { return names }
        guard connected, try edid() == current, let av else { throw G5Error("The display connection changed.") }
        // Record ownership before the call: a failed reply need not mean the timing was unchanged.
        override = timing
        guard IOAVServiceSetVirtualEDIDMode(av, 1, timing as CFData) == 0 else {
            throw G5Error("macOS rejected the temporary \(model.rawValue) timing.")
        }
        return names
    }

    func verifySplit() async throws {
        try await perform {
            guard try self.edid() == self.override else { throw G5Error("The wide timing is no longer active.") }
            try self.withController { hub in
                let mode = try SplitSelection(model: self.model, bytes: hub.status(0x1740, 4))
                guard !mode.needsChange, try hub.hasPair(), try self.model.splitConfirmed(hub.status(0x1820, 18))
                else { throw G5Error("The \(self.model.rawValue) didn’t confirm two separate 1080p outputs.") }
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
        guard selected != nil || override != nil || session.needsClose,
            try canRestore(route: SplitLink.branch(), present: Self.present) else { return }
        try session.finish {
            let hub = try controller()
            // A lost close reply can mean the original command already succeeded.
            try hub.requireIdle()
            if try hub.read(0x4b1, 1) != [0] { try hub.close() }
        }
        if let override, let av {
            if try edid() == override {
                guard IOAVServiceSetVirtualEDIDMode(av, 0, nil) == 0 else {
                    throw G5Error("Can’t restore the original display timing.")
                }
                if selected != nil { Thread.sleep(forTimeInterval: 1.2) }
            }
            self.override = nil
        }
        if let selected {
            try withController { try $0.setSplit(selected, restoring: true) }
        }
        selected = nil
        av = nil
    }

    private func controller() throws -> Controller {
        guard connected, let match = IORegistryEntryIDMatching(branch) else {
            throw G5Error("The \(model.rawValue) disconnected.")
        }
        let service = IOServiceGetMatchingService(kIOMainPortDefault, match)
        guard service != 0 else { throw G5Error("The DisplayPort connection changed.") }
        defer { IOObjectRelease(service) }
        guard let device = IODPDeviceCreateWithService(nil, service) else { throw G5Error("Cannot open DisplayPort.") }
        let hub = Controller(device: device)
        guard try model.acceptsBranch(hub.read(0x500, 13)) else {
            throw G5Error("This \(model.rawValue) hub or firmware isn’t supported.")
        }
        return hub
    }

    // The dock can accept Open even if reading the response fails. Record the obligation
    // at submission, not during preparation, and retain it until Close is confirmed.
    struct ControlSession {
        private(set) var needsClose = false

        mutating func run(open: (() -> Void) throws -> Void, close: () throws -> Void,
                          action: () throws -> Void) throws {
            let result = Result {
                try open { needsClose = true }
                try action()
            }
            try finish(close)
            try result.get()
        }

        mutating func finish(_ close: () throws -> Void) throws {
            guard needsClose else { return }
            try close()
            needsClose = false
        }
    }

    private func withController(_ action: (Controller) throws -> Void) throws {
        let hub = try controller()
        guard try hub.read(0x4b1, 1) == [0] else { throw G5Error("The dock controller is busy.") }
        try session.run(open: hub.open, close: hub.close) {
            guard try model.acceptsBoard(hub.status(0x1700, 16)) else {
                throw G5Error("This \(model.rawValue) board isn’t supported.")
            }
            try action(hub)
        }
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

        func hasPair() throws -> Bool { try SplitLink.twoSinks(read(0x200, 1)[0]) }

        private func send(_ address: UInt32, _ bytes: [UInt8]) throws {
            guard IODPDeviceWriteDPCD(device, address, bytes, UInt32(bytes.count)) == 0 else {
                throw G5Error("DisplayPort control failed.")
            }
        }

        func requireIdle() throws {
            guard try read(0x4b2, 1)[0] & 128 == 0 else { throw G5Error("The dock controller is busy.") }
        }

        private func command(_ code: UInt8, willSend: () -> Void = {}) throws {
            try requireIdle()
            willSend()
            try send(0x4b2, [128 | code])
            let deadline = DispatchTime.now() + .seconds(3)
            repeat {
                let response = try read(0x4b2, 2)
                if response[0] & 128 == 0 {
                    guard response[1] == 0 else { throw G5Error("Dock command \(code) returned \(response[1]).") }
                    return
                }
                Thread.sleep(forTimeInterval: 0.005)
            } while DispatchTime.now() < deadline
            throw G5Error("The dock controller timed out.")
        }

        func open(willSend: () -> Void) throws {
            try send(0x4c0, Array("PRIUS".utf8))
            try send(0x4bc, [0, 0, 0, 0])
            try send(0x4b8, [5, 0, 0, 0])
            try command(1, willSend: willSend)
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
        func setSplit(_ selection: SplitSelection, restoring: Bool, willWrite: () -> Void = {}) throws {
            guard let value = try selection.change(from: status(0x1740, 4), restoring: restoring) else { return }
            try send(0x4c0, [value])
            try send(0x4bc, [0x40, 0x17, 0, 0])
            try send(0x4b8, [1, 0, 0, 0])
            willWrite()
            try command(0x21)
            guard try status(0x1740, 4) == (restoring ? selection.original : selection.active) else {
                throw G5Error("The dock didn’t confirm its new display setting.")
            }
        }
    }
}
