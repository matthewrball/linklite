// SPDX-License-Identifier: GPL-2.0-or-later

import LinkLiteRotation
import XCTest
@testable import LinkLite

final class DefaultModeTests: XCTestCase {
    private func points(_ width: UInt32, _ height: UInt32) -> PixelSize {
        VirtualDisplay.defaultPoints(nativeWidth: width, nativeHeight: height)
    }

    func testMonitorsStartAtHalfOfNative() {
        XCTAssertEqual(points(3840, 2160), PixelSize(width: 1920, height: 1080))
        XCTAssertEqual(points(2160, 3840), PixelSize(width: 1080, height: 1920))
        XCTAssertEqual(points(1920, 1080), PixelSize(width: 960, height: 540))
        XCTAssertEqual(points(1280, 720), PixelSize(width: 640, height: 360))
    }

    func testPanelsTooSmallToHalveStartAtNative() {
        XCTAssertEqual(points(1024, 600), PixelSize(width: 1024, height: 600))
        XCTAssertEqual(points(600, 1024), PixelSize(width: 600, height: 1024))
        XCTAssertEqual(points(1280, 700), PixelSize(width: 1280, height: 700))
    }
}
