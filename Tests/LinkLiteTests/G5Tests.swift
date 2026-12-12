// SPDX-License-Identifier: GPL-2.0-or-later

import CoreGraphics
import IOKit
import Foundation
import ScreenCaptureKit
import XCTest
@testable import LinkLite

final class G5Tests: XCTestCase {
    // VH240a: two EDID blocks, 148.5 MHz preferred timing, second copy in CTA. Synthetic serials only.
    private func panel(_ serial: UInt8) -> Data {
        var data = Data(repeating: 0, count: 256)
        data[0..<12] = Data([0, 255, 255, 255, 255, 255, 255, 0, 0x22, 0x0e, 0x99, 0x34])
        data[12] = serial
        data[18..<25] = Data([1, 3, 128, 53, 30, 120, 0x2a])
        data[54..<72] = Data([2, 58, 128, 24, 113, 56, 45, 64, 88, 44, 69, 0, 15, 40, 33, 0, 0, 30])
        data[72..<82] = Data([0, 0, 0, 253, 0, 50, 60, 30, 80, 17])
        data[90..<108] = Data([0, 0, 0, 252, 0] + Array("HP VH240a\n   ".utf8))
        data[126] = 1
        data[128..<150] = Data([2, 3, 34, 241, 73, 0, 31, 4, 19, 3, 18, 2, 17, 1, 35, 9, 7, 7, 131, 1, 0, 0])
        data[150..<159] = Data([104, 3, 12, 0, 16, 0, 0, 34, 0])
        data[162..<180] = data[54..<72]
        for base in [0, 128] { data[base + 127] = 0 &- data[base..<(base + 127)].reduce(0, &+) }
        return data
    }

    func testWideSignalIs60HzWithBothClockLimitsAndOriginalFallback() throws {
        let native = panel(1)
        let wide = try ViewXpandDock.carrier(native, model: .hpG5)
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

    func testMixedBrandsAndBaseOnlyEDIDKeepTwo1080pTimings() throws {
        let hp = panel(1)
        var other = hp.prefix(128)
        other[8..<12] = Data([0x10, 0xac, 0x34, 0x12])
        other[19] = 4
        other[66] = 20
        other[72..<90] = Data([0, 0, 0, 252, 0] + Array("Other 24\n    ".utf8))
        other[90..<108] = hp[72..<90]
        other[126] = 0
        other[127] = 0 &- other[..<127].reduce(0, &+)
        XCTAssertTrue(ViewXpandDock.compatiblePair(native: hp, first: hp.prefix(128), second: other))
        XCTAssertTrue(ViewXpandDock.compatiblePair(native: other, first: other, second: hp.prefix(128)))
        XCTAssertEqual(ViewXpandDock.panelName(other), "Other 24")
        XCTAssertEqual(ViewXpandDock.panelName(hp.prefix(128)), "HP VH240a")
        let wide = try ViewXpandDock.carrier(other, model: .hpG5)
        XCTAssertEqual(wide.count, 128)
        XCTAssertEqual(wide[54..<66], try ViewXpandDock.carrier(hp, model: .hpG5)[54..<66])
        XCTAssertEqual(wide[108..<126], other[54..<72])
        XCTAssertEqual(wide.reduce(0, &+), 0)
    }

    func testMovedHDMIBlockAndMalformedCTA() throws {
        var data = panel(1)
        data[132..<159] = data[150..<159] + data[132..<150]
        data[255] = 0 &- data[128..<255].reduce(0, &+)
        let wide = try ViewXpandDock.carrier(data, model: .hpG5)
        XCTAssertEqual(wide[139], 56)
        XCTAssertEqual(wide[141..<159], data[141..<159])
        data[132] = 0x7f
        data[255] = 0 &- data[128..<255].reduce(0, &+)
        XCTAssertThrowsError(try ViewXpandDock.carrier(data, model: .hpG5))
    }

    func testRefusesInvalidTimingAndTwoCopiesOfTheSameMonitor() {
        let native = panel(1), other = panel(2)
        let first = native.prefix(128), second = other.prefix(128)
        XCTAssertTrue(ViewXpandDock.compatiblePair(native: native, first: first, second: second))
        XCTAssertFalse(ViewXpandDock.compatiblePair(native: native, first: first, second: first))
        XCTAssertFalse(ViewXpandDock.compatiblePair(native: native, first: second, second: first))
        XCTAssertThrowsError(try ViewXpandDock.carrier(native.prefix(128), model: .hpG5))
        XCTAssertThrowsError(try ViewXpandDock.carrier((Data([0]) + native).dropFirst(), model: .hpG5))
        for (offset, mask) in [(0, 1), (8, 128), (18, 1), (20, 128), (24, 2), (54, 1), (56, 2),
                              (59, 4), (71, 128), (126, 2), (127, 1), (128, 1), (130, 128), (255, 1)] {
            var invalid = native
            invalid[offset] ^= UInt8(mask)
            if offset != 127 && offset != 255 {
                let base = (offset / 128) * 128
                invalid[base + 127] = 0 &- invalid[base..<(base + 127)].reduce(0, &+)
            }
            XCTAssertThrowsError(try ViewXpandDock.carrier(invalid, model: .hpG5), "EDID byte \(offset)")
            if offset < 128 {
                XCTAssertFalse(ViewXpandDock.compatiblePair(native: native, first: first, second: invalid.prefix(128)))
            }
        }
    }

    func testReadOnlySpanRequiresTwoSinksAndAnUnscaledProgressiveMode() {
        XCTAssertTrue(SplitLink.twoSinks(2))
        XCTAssertTrue(SplitLink.twoSinks(0x42))
        for count: UInt8 in [0, 1, 3, 0x82, 0xff] { XCTAssertFalse(SplitLink.twoSinks(count)) }
        func accepts(width: Int = 3840, height: Int = 1080, pixels: Int = 3840,
                     refresh: Double = 60, flags: UInt32 = 0) -> Bool {
            SplitLink.acceptsMode(width: width, height: height, pixelsWide: pixels, pixelsHigh: 1080,
                                  hz: refresh, flags: flags)
        }
        XCTAssertTrue(accepts())
        XCTAssertFalse(accepts(width: 1920, height: 540))
        XCTAssertFalse(accepts(width: 1920, pixels: 1920))
        XCTAssertFalse(accepts(pixels: 7680))
        XCTAssertFalse(accepts(refresh: 30))
        XCTAssertFalse(accepts(flags: UInt32(kDisplayModeInterlacedFlag)))
        XCTAssertFalse(accepts(flags: UInt32(kDisplayModeStretchedFlag)))
    }

    func testSpanConsentNeverComesFromG5OrAnotherDisplay() throws {
        let suite = "LinkLiteTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let hp = SplitLink.managed(ViewXpandDock(model: .hpG5, usbID: 42, branch: 1))
        let dell = SplitLink.managed(ViewXpandDock(model: .wd19, usbID: 43, branch: 2))
        let lenovo = SplitLink.managed(ViewXpandDock(model: .thinkPad, usbID: 44, branch: 3))
        let span = SplitLink.span(display: 2, uuid: "first", branch: 4)
        let reconnect = SplitLink.span(display: 6, uuid: "first", branch: 9)
        let another = SplitLink.span(display: 2, uuid: "second", branch: 4)
        XCTAssertTrue(hp.enabled(in: defaults))
        XCTAssertFalse(span.enabled(in: defaults))
        defaults.set(true, forKey: span.enableKey)
        defaults.set(true, forKey: hp.enableKey)
        XCTAssertTrue(reconnect.enabled(in: defaults))
        XCTAssertFalse(another.enabled(in: defaults))
        XCTAssertFalse(hp.enabled(in: defaults))
        XCTAssertTrue(dell.enabled(in: defaults))
        XCTAssertTrue(lenovo.enabled(in: defaults))
        defaults.set(true, forKey: dell.enableKey)
        defaults.set(true, forKey: dell.swapKey)
        let reattached = SplitLink.managed(ViewXpandDock(model: .wd19, usbID: 99, branch: 7))
        XCTAssertFalse(reattached.enabled(in: defaults))
        XCTAssertTrue(defaults.bool(forKey: reattached.swapKey))
        XCTAssertTrue(lenovo.enabled(in: defaults))
        XCTAssertFalse(defaults.bool(forKey: lenovo.swapKey))
    }

    func testOnlyMatchedDellAndThinkPadFirmwareAndBoardPass() {
        let dell: [UInt8] = [0x90, 0xcc, 0x24, 83, 89, 78, 65, 0x53, 0x31, 0x10, 5, 6, 3]
        let lenovo: [UInt8] = [0x90, 0xcc, 0x24, 83, 89, 78, 65, 0x53, 0x22, 0x10, 5, 7, 1]
        let dellBoard: [UInt8] = [32, 0, 0x83, 0x83, 0, 0, 0x44, 0, 0, 0, 0, 0, 0, 0, 1, 3]
        let lenovoBoard: [UInt8] = [32, 0, 0x87, 0x83, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0x53]
        for (model, id, board) in [(DockModel.wd19, dell, dellBoard), (.thinkPad, lenovo, lenovoBoard)] {
            XCTAssertTrue(model.acceptsBranch(id))
            XCTAssertTrue(model.acceptsBoard(board))
            for other in DockModel.allCases where other != model {
                XCTAssertFalse(other.acceptsBranch(id))
                XCTAssertFalse(other.acceptsBoard(board))
            }
            for i in [0, 3, 7, 8, 10, 11, 12] {
                var unknown = id
                unknown[i] ^= 1
                XCTAssertFalse(model.acceptsBranch(unknown))
            }
            for i in [0, 2, 3, 14, 15] {
                var unknown = board
                unknown[i] ^= 1
                XCTAssertFalse(model.acceptsBoard(unknown))
            }
            XCTAssertFalse(model.acceptsBranch(Array(id.dropLast())))
            XCTAssertFalse(model.acceptsBoard(Array(board.dropLast())))
        }
        XCTAssertTrue(DockModel.wd19.acceptsBranch(dell.prefix(10) + [5, 3, 10]))
        XCTAssertFalse(DockModel.wd19.acceptsBranch(dell.prefix(10) + [5, 3, 16]))
        XCTAssertFalse(DockModel.thinkPad.acceptsBranch(lenovo.prefix(10) + [5, 7, 7]))
    }

    func testNewDockCarriersAreDistinctAndKeep1080pFallback() throws {
        let native = panel(1)
        let hp = try ViewXpandDock.carrier(native, model: .hpG5)
        let dell = try ViewXpandDock.carrier(native, model: .wd19)
        let lenovo = try ViewXpandDock.carrier(native, model: .thinkPad)
        XCTAssertNotEqual(dell[8..<12], lenovo[8..<12])
        for wide in [dell, lenovo] {
            XCTAssertNotEqual(wide[8..<12], hp[8..<12])
            XCTAssertEqual(wide[54..<66], hp[54..<66])
            XCTAssertEqual(wide[162..<180], native[54..<72])
            XCTAssertEqual(wide.prefix(128).reduce(0, &+), 0)
            XCTAssertEqual(wide.suffix(128).reduce(0, &+), 0)
        }
        XCTAssertEqual(ViewXpandDock.panelName(dell), "WD19 Output")
        XCTAssertEqual(ViewXpandDock.panelName(lenovo), "40AN Output")
    }

    func testOnlySupportedPortPairCanLeaveMirrorModeOrConfirmSplit() {
        let mirror: [UInt8] = [2, 0x52, 7, 128, 7, 128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 56, 3]
        let wide: [UInt8] = [2, 0x52, 15, 0, 7, 128, 0, 0, 0, 0, 7, 128, 0, 1, 0, 4, 56, 3]
        for model in [DockModel.wd19, .thinkPad] {
            XCTAssertTrue(model.mirrorReady(mirror))
            XCTAssertFalse(model.mirrorReady(wide))
            XCTAssertFalse(model.splitConfirmed(mirror))
            XCTAssertTrue(model.splitConfirmed(wide))
            for offset in [1, 2, 4, 15] {
                var wrong = mirror
                wrong[offset] ^= 1
                XCTAssertFalse(model.mirrorReady(wrong))
            }
            for offset in [1, 2, 4, 6, 10, 13, 15] {
                var wrong = wide
                wrong[offset] ^= 1
                XCTAssertFalse(model.splitConfirmed(wrong))
            }
            XCTAssertFalse(model.mirrorReady([]))
            XCTAssertFalse(model.splitConfirmed(Array(wide.dropLast())))
        }
        XCTAssertFalse(DockModel.hpG5.mirrorReady(mirror))
        XCTAssertFalse(DockModel.hpG5.splitConfirmed(wide))
    }

    func testRollbackPreservesDockSettingsAndRefusesConcurrentChanges() throws {
        let mirror: [UInt8] = [0xb3, 0xa4, 0x20, 0x10]
        let split: [UInt8] = [0xb2, 0xa4, 0x20, 0x10]
        for model in [DockModel.wd19, .thinkPad] {
            let selection = try SplitSelection(model: model, bytes: mirror)
            XCTAssertEqual(try selection.change(from: mirror, restoring: false), 0xb2)
            XCTAssertEqual(try selection.change(from: split, restoring: true), 0xb3)
            XCTAssertNil(try selection.change(from: mirror, restoring: true))
            XCTAssertThrowsError(try selection.change(from: split, restoring: false))
            XCTAssertThrowsError(try selection.change(from: [0xb2, 0, 0, 0], restoring: true))
            let preexisting = try SplitSelection(model: model, bytes: split)
            XCTAssertNil(try preexisting.change(from: split, restoring: false))
            XCTAssertNil(try preexisting.change(from: split, restoring: true))
            for data: [UInt8] in [[], [3], [4, 0, 0, 0], [0, 0, 0, 0]] {
                XCTAssertThrowsError(try SplitSelection(model: model, bytes: data))
            }
        }
        XCTAssertThrowsError(try SplitSelection(model: .hpG5, bytes: mirror))
    }

    func testStopSharingDisablesBothDesktopsEvenAfterWakeOrReconnect() throws {
        let suite = "LinkLiteTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let hp = SplitLink.managed(ViewXpandDock(model: .hpG5, usbID: 17, branch: 23))
        let span = SplitLink.span(display: 5, uuid: "approved", branch: 23)
        let stopped = SCStreamError.Code.userStopped.rawValue
        for link in [hp, span] {
            link.setEnabled(true, in: defaults)
            for error in [NSError(domain: SCStreamErrorDomain, code: SCStreamError.Code.noCaptureSource.rawValue),
                          NSError(domain: NSCocoaErrorDomain, code: stopped)] {
                XCTAssertFalse(link.disableIfUserStopped(error, in: defaults))
                XCTAssertTrue(link.enabled(in: defaults))
            }
            for code in [stopped, SCStreamError.Code.userDeclined.rawValue] {
                XCTAssertTrue(link.disableIfUserStopped(NSError(domain: SCStreamErrorDomain, code: code), in: defaults))
                let action = G5Activity().action(state: .paused, both: true, retry: true, enabled: link.enabled(in: defaults))
                XCTAssertEqual(action, .release(.disabled))
                link.setEnabled(true, in: defaults)
                XCTAssertTrue(link.enabled(in: defaults))
            }
        }
    }

    func testSpanRestoreRequiresOriginalDisplayButNotAUniqueBranch() {
        let span = SplitLink.span(display: 5, uuid: "original", branch: 23)
        XCTAssertTrue(span.canRestorePosition(display: 5, uuid: "original"))
        XCTAssertFalse(span.canRestorePosition(display: 5, uuid: "replacement"))
        XCTAssertFalse(span.canRestorePosition(display: 9, uuid: "original"))
    }

    func testFailedOpenOnlyClosesSubmittedSessionsAndKeepsUnconfirmedCloseForRetry() throws {
        var session = ViewXpandDock.ControlSession()
        let failure = G5Error("Lost reply")
        var closes = 0
        XCTAssertThrowsError(try session.run(open: { _ in throw failure }, close: { closes += 1 }) {
            XCTFail("Setup failed before submission")
        })
        XCTAssertEqual(closes, 0)
        XCTAssertThrowsError(try session.run(open: { submit in submit(); throw failure }, close: {
            closes += 1
            throw failure
        }) {
            XCTFail("Open wasn't confirmed")
        })
        XCTAssertEqual(closes, 1)
        XCTAssertTrue(session.needsClose)
        try session.finish { closes += 1 }
        try session.finish { closes += 1 }
        XCTAssertEqual(closes, 2)
        XCTAssertFalse(session.needsClose)
        XCTAssertThrowsError(try session.run(open: { $0() }, close: { closes += 1 }) { throw failure })
        XCTAssertEqual(closes, 3)
        XCTAssertFalse(session.needsClose)
    }

    func testSpanPollKeepsConsentAcrossTwoOneTwoSinks() {
        let activity = G5Activity()
        let link = SplitLink.span(display: 3, uuid: "approved", branch: 12)
        let suite = "LinkLiteTests.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suite) else { return XCTFail("Unavailable preferences") }
        defer { defaults.removePersistentDomain(forName: suite) }
        func action(_ state: G5State, sinks: UInt8) -> G5Activity.Action {
            activity.action(state: state, both: SplitLink.twoSinks(sinks), retry: false,
                            enabled: link.enabled(in: defaults))
        }
        XCTAssertEqual(action(.absent, sinks: 1), .release(.absent))
        XCTAssertEqual(action(.absent, sinks: 2), .release(.disabled))
        defaults.set(true, forKey: link.enableKey)
        XCTAssertEqual(action(.disabled, sinks: 2), .connect)
        XCTAssertEqual(action(.live, sinks: 1), .release(.waiting))
        XCTAssertEqual(action(.waiting, sinks: 2), .connect)
    }

    func testWideInputAloneDoesNotProveTwoIndependentOutputs() {
        let live: [UInt8] = [2, 0x62, 15, 0, 7, 128, 0, 0, 0, 0, 7, 128, 0, 1, 1, 4, 56, 3]
        XCTAssertTrue(DockModel.hpG5.splitConfirmed(live))
        var cloned = live
        cloned[10] = 0
        cloned[11] = 0
        XCTAssertFalse(DockModel.hpG5.splitConfirmed(cloned))
        XCTAssertFalse(DockModel.hpG5.splitConfirmed(Array(live.dropLast())))
        for offset in [0, 2, 4, 8, 13, 16] {
            var wrong = live
            wrong[offset] ^= 1
            XCTAssertFalse(DockModel.hpG5.splitConfirmed(wrong))
        }
    }

    func testAutomaticStartReconnectAndFailureLatch() {
        let activity = G5Activity()
        XCTAssertEqual(activity.action(state: .absent, both: true, retry: false, enabled: true), .connect)
        XCTAssertEqual(activity.action(state: .live, both: false, retry: false, enabled: true), .release(.waiting))
        XCTAssertEqual(activity.action(state: .waiting, both: true, retry: false, enabled: true), .connect)
        XCTAssertEqual(activity.action(state: .live, both: true, retry: true, enabled: true), .keep)
        XCTAssertEqual(activity.action(state: .failed("timing"), both: true, retry: false, enabled: true), .keep)
        XCTAssertEqual(activity.action(state: .failed("timing"), both: true, retry: true, enabled: true), .connect)
    }

    @MainActor
    func testSecondBranchDefersOriginalCleanupUntilItLeaves() async {
        let controller = G5Controller()
        defer { controller.stop() }
        let dock = ViewXpandDock(model: .wd19, usbID: 17, branch: 23)
        let routes: [(id: UInt64, model: DockModel?)?] = [nil, (31, .wd19), (23, .wd19)]
        var checks = routes.makeIterator()
        var restorations = 0
        await controller.restore(to: .absent) {
            guard let route = checks.next() else { return XCTFail("Retried a completed restore") }
            if try dock.canRestore(route: route, present: { $0 == 17 || $0 == 23 }) { restorations += 1 }
        }
        guard case .failed = controller.state else { return XCTFail("An ambiguous route dropped pending cleanup") }
        await controller.retryRestore()
        XCTAssertEqual(restorations, 0, "A second dock of the same model must not inherit the change")
        await controller.retryRestore()
        XCTAssertEqual(controller.state, .absent)
        await controller.retryRestore()
        XCTAssertEqual(restorations, 1)
    }

    func testLostRegistryEndpointDoesNotBlockAReplacementOrRestoreToIt() throws {
        let dock = ViewXpandDock(model: .thinkPad, usbID: 17, branch: 23)
        XCTAssertFalse(try dock.canRestore(route: (31, .thinkPad), present: { $0 == 17 || $0 == 31 }))
        XCTAssertFalse(try dock.canRestore(route: (23, .thinkPad), present: { $0 == 18 || $0 == 23 }))
        XCTAssertThrowsError(try dock.canRestore(route: (23, .wd19), present: { $0 == 17 || $0 == 23 }))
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
            XCTAssertEqual(activity.action(state: .paused, both: true, retry: true, enabled: true), .keep)
            activity.locked = false
            activity.asleep = false
            XCTAssertEqual(activity.action(state: .paused, both: true, retry: true, enabled: true), .resume)
            XCTAssertEqual(activity.action(state: .paused, both: false, retry: true, enabled: true), .release(.waiting))
        }
    }
}
