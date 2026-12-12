// SPDX-License-Identifier: GPL-2.0-or-later

import Foundation
import XCTest
@testable import LinkLite

final class G5Tests: XCTestCase {
    // VH240a: two EDID blocks, 148.5 MHz preferred timing, second copy in CTA. Synthetic serials only.
    private func panel(_ serial: UInt8) -> Data {
        var data = Data(repeating: 0, count: 256)
        data[0..<12] = Data([0, 255, 255, 255, 255, 255, 255, 0, 0x22, 0x0e, 0x99, 0x34])
        data[12] = serial
        data[18..<24] = Data([1, 3, 128, 53, 30, 120])
        data[54..<72] = Data([2, 58, 128, 24, 113, 56, 45, 64, 88, 44, 69, 0, 15, 40, 33, 0, 0, 30])
        data[72..<82] = Data([0, 0, 0, 253, 0, 50, 60, 30, 80, 17])
        data[90..<108] = Data([0, 0, 0, 252, 0] + Array("HP VH240a\n   ".utf8))
        data[126] = 1
        data[128..<131] = Data([2, 3, 34])
        data[150..<159] = Data([104, 3, 12, 0, 16, 0, 0, 34, 0])
        data[162..<180] = data[54..<72]
        for base in [0, 128] { data[base + 127] = 0 &- data[base..<(base + 127)].reduce(0, &+) }
        return data
    }

    func testWideSignalIs60HzWithBothClockLimitsAndOriginalFallback() throws {
        let native = panel(1)
        let wide = try G5Dock.carrier(native)
        XCTAssertEqual(wide.count, 256)
        for base in [0, 128] { XCTAssertEqual(wide[base..<(base + 128)].reduce(0, &+), 0) }
        let pixels = Int(wide[56]) + (Int(wide[58] >> 4) << 8)
        let lines = Int(wide[59]) + (Int(wide[61] >> 4) << 8)
        let clock = (Int(wide[54]) + 256 * Int(wide[55])) * 10_000
        XCTAssertEqual(pixels, 3840)
        XCTAssertEqual(lines, 1080)
        XCTAssertEqual(clock, (pixels + 280) * (lines + 45) * 60)
        XCTAssertGreaterThanOrEqual(Int(wide[81]) * 10_000_000, clock)
        XCTAssertGreaterThanOrEqual(Int(wide[157]) * 5_000_000, clock)
        XCTAssertEqual(wide[162..<180], native[54..<72])
        XCTAssertNotEqual(wide[10..<12], native[10..<12])
    }

    func testRefusesUnknownEDIDAndTwoCopiesOfTheSameMonitor() {
        let native = panel(1), other = panel(2)
        let first = native.prefix(128), second = other.prefix(128)
        XCTAssertTrue(G5Dock.compatiblePair(native: native, first: first, second: second))
        XCTAssertFalse(G5Dock.compatiblePair(native: native, first: first, second: first))
        XCTAssertFalse(G5Dock.compatiblePair(native: native, first: second, second: first))
        XCTAssertThrowsError(try G5Dock.carrier(native.prefix(128)))
        XCTAssertThrowsError(try G5Dock.carrier((Data([0]) + native).dropFirst()))
        for offset in [10, 54, 95, 127, 150, 157, 162, 255] {
            var invalid = native
            invalid[offset] ^= 1
            if offset != 127 && offset != 255 {
                let base = (offset / 128) * 128
                invalid[base + 127] = 0 &- invalid[base..<(base + 127)].reduce(0, &+)
            }
            XCTAssertThrowsError(try G5Dock.carrier(invalid), "EDID byte \(offset)")
            if offset < 128 {
                XCTAssertFalse(G5Dock.compatiblePair(native: native, first: first, second: invalid.prefix(128)))
            }
        }
    }

    func testWideInputAloneDoesNotProveTwoIndependentOutputs() {
        let live: [UInt8] = [2, 0x62, 15, 0, 7, 128, 0, 0, 0, 0, 7, 128, 0, 1, 1, 4, 56, 3]
        XCTAssertTrue(G5Dock.splitConfirmed(live))
        var cloned = live
        cloned[10] = 0
        cloned[11] = 0
        XCTAssertFalse(G5Dock.splitConfirmed(cloned))
        XCTAssertFalse(G5Dock.splitConfirmed(Array(live.dropLast())))
        for offset in [0, 2, 4, 8, 13, 16] {
            var wrong = live
            wrong[offset] ^= 1
            XCTAssertFalse(G5Dock.splitConfirmed(wrong))
        }
    }

    func testAutomaticStartReconnectAndFailureLatch() {
        let activity = G5Activity()
        XCTAssertEqual(activity.action(state: .absent, both: true, retry: false), .connect)
        XCTAssertEqual(activity.action(state: .live, both: false, retry: false), .wait)
        XCTAssertEqual(activity.action(state: .waiting, both: true, retry: false), .connect)
        XCTAssertEqual(activity.action(state: .live, both: true, retry: true), .keep)
        XCTAssertEqual(activity.action(state: .failed("timing"), both: true, retry: false), .keep)
        XCTAssertEqual(activity.action(state: .failed("timing"), both: true, retry: true), .connect)
    }

    @MainActor
    func testTransientRestoreErrorKeepsOriginalCleanupUntilItSucceeds() async {
        let controller = G5Controller()
        var attempts = 0
        await controller.restore(to: .disabled) {
            attempts += 1
            if attempts == 1 { throw G5Error("Display service busy.") }
        }
        guard case .failed(let message) = controller.state else {
            return XCTFail("LinkLite reported extension off while the wide timing was still active")
        }
        XCTAssertTrue(message.contains("Display service busy."))
        await controller.retryRestore()
        XCTAssertEqual(controller.state, .disabled)
        await controller.retryRestore()
        XCTAssertEqual(attempts, 2, "A completed cleanup must not overwrite a later display setting")
    }

    func testWakeAndUnlockResumeOnlyWhenBothHaveHappened() {
        for wakeFirst in [true, false] {
            var activity = G5Activity(asleep: true, locked: true)
            if wakeFirst { activity.asleep = false } else { activity.locked = false }
            XCTAssertEqual(activity.action(state: .paused, both: true, retry: true), .keep)
            activity.locked = false
            activity.asleep = false
            XCTAssertEqual(activity.action(state: .paused, both: true, retry: true), .resume)
            XCTAssertEqual(activity.action(state: .paused, both: false, retry: true), .wait)
        }
    }
}
