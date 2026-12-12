// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import CDLLite
import CoreMedia
import CoreVideo
import LinkLiteCore
import LinkLiteRotation
@preconcurrency import ScreenCaptureKit

extension NSScreen {
    fileprivate var displayID: CGDirectDisplayID {
        (deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
    }
}

private func independent(_ id: CGDirectDisplayID, width: Int) -> Bool {
    id != 0 && CGDisplayIsActive(id) != 0 && CGDisplayIsBuiltin(id) == 0 && CGDisplayIsInMirrorSet(id) == 0
        && CGDisplayPixelsWide(id) == width && CGDisplayPixelsHigh(id) == 1080
}

// One stream per virtual display, never a capture of the laptop or the physical output.
@MainActor
private final class Desktop: NSObject, @preconcurrency SCStreamOutput, SCStreamDelegate {
    private var display: CGVirtualDisplay?
    let layer = CALayer()
    private var stream: SCStream?
    private(set) var frame: CVPixelBuffer?
    var id: CGDirectDisplayID { display?.displayID ?? 0 }
    var onFailure: ((Error) -> Void)?

    init(side: String, serial: UInt32) throws {
        let descriptor = CGVirtualDisplayDescriptor()
        descriptor.queue = .main
        descriptor.name = "LinkLite \(side)"
        descriptor.vendorID = 0x4c4c
        descriptor.productID = 0x0353
        descriptor.serialNum = serial
        descriptor.maxPixelsWide = 1920
        descriptor.maxPixelsHigh = 1080
        descriptor.sizeInMillimeters = CGSize(width: 527, height: 296)
        descriptor.redPrimary = CGPoint(x: 0.64, y: 0.33)
        descriptor.greenPrimary = CGPoint(x: 0.30, y: 0.60)
        descriptor.bluePrimary = CGPoint(x: 0.15, y: 0.06)
        descriptor.whitePoint = CGPoint(x: 0.3127, y: 0.3290)
        let settings = CGVirtualDisplaySettings()
        settings.hiDPI = 0
        settings.modes = [CGVirtualDisplayMode(width: 1920, height: 1080, refreshRate: 60)]
        guard let display = CGVirtualDisplay(descriptor: descriptor), display.apply(settings) else {
            throw G5Error("macOS couldn't create the \(side) desktop.")
        }
        self.display = display
    }

    func start() async throws {
        let source = try await DisplayCapture.shareableDisplay(id)
        try Task.checkCancellation()
        guard source.displayID == id, independent(id, width: 1920) else {
            throw G5Error("Can't use a mirrored desktop.")
        }
        let config = SCStreamConfiguration()
        config.width = 1920
        config.height = 1080
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.queueDepth = 4
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.showsCursor = true
        config.colorSpaceName = CGColorSpace.sRGB
        let filter = SCContentFilter(display: source, excludingWindows: [])
        let capture = SCStream(filter: filter, configuration: config, delegate: self)
        try capture.addStreamOutput(self, type: .screen, sampleHandlerQueue: .main)
        stream = capture
        // The first usable frame is the readiness signal; the OS can omit a start completion on lock.
        Task { @MainActor [weak self] in
            guard self?.stream === capture else { return }
            do {
                try await capture.startCapture()
            } catch {
                if self?.stream === capture { self?.onFailure?(error) }
            }
        }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard self.stream === stream, type == .screen, sample.isValid,
            let attachment =
                (CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]])?.first,
            attachment[.status] as? Int == SCFrameStatus.complete.rawValue,
            let buffer = sample.imageBuffer, CVPixelBufferGetWidth(buffer) == 1920,
            CVPixelBufferGetHeight(buffer) == 1080,
            let surface = CVPixelBufferGetIOSurface(buffer)?.takeUnretainedValue()
        else { return }
        // Queue is the main queue. Retain the current buffer so the producer cannot recycle it mid-frame.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.contents = surface
        frame = buffer
        CATransaction.commit()
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        Task { @MainActor in
            if self.stream === stream { self.onFailure?(error) }
        }
    }

    func pause() {
        onFailure = nil
        stream?.stopCapture(completionHandler: nil)
        stream = nil
        layer.contents = nil
        frame = nil
    }

    func stop() {
        pause()
        display = nil
    }
}

@MainActor
final class G5Output {
    private var desktops: [Desktop] = []
    private var carrier: CGDirectDisplayID = 0
    private let main = CGMainDisplayID()
    private let originalOrigin: CGPoint?
    private var output: NSWindow?
    var onFailure: ((Error) -> Void)?
    var swapped: Bool { didSet { positionLayers() } }

    init(swapped: Bool) {
        self.swapped = swapped
        originalOrigin = Self.nativeScreen.map { CGDisplayBounds($0.displayID).origin }
    }

    private static var nativeScreen: NSScreen? {
        NSScreen.screens.first {
            let id = $0.displayID
            return independent(id, width: 1920) && CGDisplayVendorNumber(id) == 0x220e
                && CGDisplayModelNumber(id) == 0x3499 && CGDisplayCopyDisplayMode(id)?.refreshRate == 60
        }
    }

    private static var wideScreen: NSScreen? {
        NSScreen.screens.first {
            let id = $0.displayID
            return independent(id, width: 3840) && CGDisplayVendorNumber(id) == 0x220e
                && CGDisplayModelNumber(id) == 0x5353 && $0.backingScaleFactor == 1
                && CGDisplayCopyDisplayMode(id)?.refreshRate == 60
        }
    }

    static var candidate: Bool {
        CGDisplayIsBuiltin(CGMainDisplayID()) != 0 && NSScreen.screens.count == 2
            && (nativeScreen != nil || wideScreen != nil)
    }

    private func waitFor(_ message: String, retries: Int = 50, until ready: () -> Bool) async throws {
        let result = await PollWait.firstValue(retries: retries, interval: .milliseconds(100)) {
            ready() ? true : nil
        }
        try Task.checkCancellation()
        if result == nil { throw G5Error(message) }
    }

    func connect(to dock: G5Dock) async throws {
        guard Self.candidate else { throw G5Error("The display arrangement changed.") }
        try await dock.activate()
        try await waitFor("macOS didn't activate the G5 output.", retries: 200) { Self.wideScreen != nil }
        guard let screen = Self.wideScreen else { throw G5Error("The G5 output disconnected.") }
        carrier = screen.displayID
        try await dock.verifySplit()
        try Task.checkCancellation()
        desktops = try [Desktop(side: "Left", serial: 1), Desktop(side: "Right", serial: 2)]
        try await waitFor("The two desktops didn't become available.") {
            self.desktops.allSatisfy { independent($0.id, width: 1920) } && NSScreen.screens.count == 4
        }
        try arrange(above: main)
        try await waitFor("macOS didn't apply the G5 layout.") { self.validLayout }
        try await resume()
    }

    func resume() async throws {
        guard validLayout else { throw G5Error("The G5 display arrangement changed.") }
        for desktop in desktops {
            desktop.onFailure = { [weak self] error in self?.onFailure?(error) }
            try await desktop.start()
        }
        try await waitFor("No frames received from one of the desktops.") {
            self.desktops.allSatisfy { $0.frame != nil }
        }
        try showOutput()
    }

    private func showOutput() throws {
        guard validLayout, let screen = NSScreen.screens.first(where: { $0.displayID == carrier }) else {
            throw G5Error("G5 output changed during setup.")
        }
        let window = NSWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.hasShadow = false
        window.ignoresMouseEvents = true
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        window.level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        window.contentView?.wantsLayer = true
        for desktop in desktops { window.contentView?.layer?.addSublayer(desktop.layer) }
        positionLayers()
        window.setFrame(screen.frame, display: true)
        window.orderFrontRegardless()
        output = window
        guard window.screen?.displayID == carrier, window.frame == screen.frame else {
            throw G5Error("G5 output didn't cover both panels.")
        }
    }

    private func arrange(above main: CGDirectDisplayID) throws {
        guard main == CGMainDisplayID(), independent(carrier, width: 3840) else {
            throw G5Error("The physical display layout changed.")
        }
        var config: CGDisplayConfigRef?
        let center = Int32(CGDisplayBounds(main).midX)
        guard CGBeginDisplayConfiguration(&config) == .success, let config else {
            throw G5Error("Can't begin a display layout change.")
        }
        // WindowServer snaps adjacent origins to even coordinates. Touch only the top-right
        // corner so the pointer has no shared edge with the output-only screen.
        guard CGConfigureDisplayOrigin(config, desktops[0].id, center - 1920, -1080) == .success,
            CGConfigureDisplayOrigin(config, desktops[1].id, center, -1080) == .success,
            CGConfigureDisplayOrigin(config, carrier, center + 1920, -2160) == .success
        else {
            CGCancelDisplayConfiguration(config)
            throw G5Error("Can't position the two separate desktops.")
        }
        guard CGCompleteDisplayConfiguration(config, .forAppOnly) == .success else {
            throw G5Error("macOS rejected the G5 layout.")
        }
    }

    var validLayout: Bool {
        guard main == CGMainDisplayID(), NSScreen.screens.count == 4, Self.wideScreen?.displayID == carrier,
            desktops.count == 2, output == nil || output?.screen?.displayID == carrier,
            desktops.allSatisfy({ independent($0.id, width: 1920) }),
            let screen = NSScreen.screens.first(where: { $0.displayID == carrier })
        else { return false }
        let left = CGDisplayBounds(desktops[0].id)
        let right = CGDisplayBounds(desktops[1].id)
        let wide = CGDisplayBounds(carrier)
        return left.maxX == right.minX && left.minY == right.minY && wide.minX == right.maxX
            && wide.maxY == right.minY && screen.frame.minX == wide.minX && screen.frame.size == wide.size
    }

    private func positionLayers() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (index, desktop) in desktops.enumerated() {
            desktop.layer.frame = CGRect(x: (swapped ? 1 - index : index) * 1920, y: 0, width: 1920, height: 1080)
        }
        CATransaction.commit()
    }

    func pause() {
        output?.orderOut(nil)
        output = nil
        for desktop in desktops {
            desktop.pause()
            desktop.layer.removeFromSuperlayer()
        }
    }

    func stop() {
        pause()
        for desktop in desktops { desktop.stop() }
        desktops.removeAll()
    }

    func restorePosition() throws {
        // The physical ID can survive the EDID transition. Never reposition a replacement display.
        guard let originalOrigin, CGMainDisplayID() == main, independent(carrier, width: 1920),
              CGDisplayVendorNumber(carrier) == 0x220e, CGDisplayModelNumber(carrier) == 0x3499,
              CGDisplayBounds(carrier).origin != originalOrigin else { return }
        var config: CGDisplayConfigRef?
        guard CGBeginDisplayConfiguration(&config) == .success, let config else {
            throw G5Error("Can't restore the previous arrangement.")
        }
        guard CGConfigureDisplayOrigin(config, carrier, Int32(originalOrigin.x), Int32(originalOrigin.y)) == .success else {
            CGCancelDisplayConfiguration(config)
            throw G5Error("Can't restore the previous display position.")
        }
        guard CGCompleteDisplayConfiguration(config, .forSession) == .success else {
            throw G5Error("macOS rejected the original display position.")
        }
    }
}
