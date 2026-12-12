// SPDX-License-Identifier: GPL-2.0-or-later

import AppKit
import LinkLiteRotation
import SwiftUI

/// What the menu-bar panel shows. AppDelegate refreshes it from DisplayHost, SMAppService and
/// UpdateManager, and supplies the actions.
@MainActor
final class PanelModel: ObservableObject {
    enum Status: Equatable {
        case starting, searching, connected, retrying, needsPermission, g5
    }

    struct Monitor: Identifiable, Equatable {
        let id: UInt8
        let name: String
        let detail: String
        let problem: String?
        /// The head has no display yet because macOS has not released the monitor's identity.
        var waiting = false
        /// A stream has started. Without one and without a problem the head is starting or retrying, and is not
        /// shown as live.
        var capturing = false
        var orientation: DisplayOrientation = .standard
        /// Whether the rotation follows this monitor or is kept per port (see OrientationPreferences).
        var rotationScope: MonitorKey.RotationScope = .followsMonitor
        /// A usable frame has arrived for the current capture. "Live" is shown only then.
        var isLive = false
    }

    @Published var status: Status = .starting
    @Published var message = ""
    /// Shown in place of the subtitle while a capture's stop is unconfirmed. Nil when none is.
    @Published var stopProblem: String?
    @Published var monitors: [Monitor] = []
    @Published var g5: G5State = .absent
    @Published var g5Enabled = false
    @Published var splitDock: DockModel?
    var toggleG5: () -> Void = {}
    var swapG5: () -> Void = {}
    var retryG5: () -> Void = {}
    @Published var openAtLogin = false
    @Published var loginNeedsApproval = false
    @Published var updatesAvailable = false
    @Published var automaticUpdates = false
    @Published var canCheckForUpdates = false
    @Published var isSettingsExpanded = false

    /// Nil on macOS 12, where SMAppService does not exist; the setting is then not shown.
    var toggleOpenAtLogin: (() -> Void)?
    /// Head number and the rotation chosen for it.
    var setOrientation: (UInt8, DisplayOrientation) -> Void = { _, _ in }
    var toggleAutomaticUpdates: () -> Void = {}
    var checkForUpdates: () -> Void = {}
    var openScreenRecordingSettings: () -> Void = {}
    var quit: () -> Void = {}
}

/// The brand mint, from the icon.
private let mint = Color(red: 0.18, green: 0.65, blue: 0.48)

/// Shared by SwiftUI and the native panel, which clips its window only after a collapse finishes.
@MainActor
enum DisclosureMotion {
    static let duration = 0.14
    static let animation = Animation.timingCurve(0.22, 0.61, 0.36, 1, duration: duration)
    /// Content appearing below other cards fades in and settles from 97% scale at its own top edge,
    /// so it never slides over the cards above it. Leaving is a plain fade.
    static let reveal = AnyTransition.asymmetric(
        insertion: .opacity.combined(with: .scale(scale: 0.97, anchor: .top)),
        removal: .opacity
    )
}

struct PanelView: View {
    @ObservedObject var model: PanelModel
    let onSizeChange: (CGSize) -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header
            StatusCard(model: model)
            if !model.monitors.isEmpty {
                VStack(spacing: 6) {
                    ForEach(model.monitors) { monitor in
                        MonitorCard(monitor: monitor, allowsRotation: model.g5 == .absent) {
                            model.setOrientation(monitor.id, $0)
                        }
                        .transition(DisclosureMotion.reveal)
                    }
                }
                .transition(DisclosureMotion.reveal)
            }
            if model.g5 != .absent {
                VStack(spacing: 0) {
                    SettingRow(symbol: "display.2",
                               title: model.splitDock.map { "Extend \($0.rawValue) displays" } ?? "Use two desktops",
                               subtitle: nil, isOn: model.g5Enabled, action: model.toggleG5)
                    if model.g5 == .live {
                        Button(action: model.swapG5) {
                            Label("Swap left and right", systemImage: "arrow.left.arrow.right")
                                .frame(maxWidth: .infinity)
                        }
                        .padding(.horizontal, 10)
                        .padding(.bottom, 6)
                    }
                }
                .padding(.vertical, 4)
                .card()
            }
            if model.isSettingsExpanded, model.toggleOpenAtLogin != nil || model.updatesAvailable {
                settings.transition(DisclosureMotion.reveal)
            }
            Divider().padding(.horizontal, 4).opacity(0.5)
            footer
        }
        .padding(14)
        .frame(width: 336)
        .overlay(alignment: .bottomTrailing) {
            Button {
                withAnimation(disclosureAnimation) {
                    model.isSettingsExpanded.toggle()
                }
            } label: {
                Color.clear.frame(width: 104, height: 56).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(model.isSettingsExpanded ? "Hide settings" : "Show settings")
            .accessibilityLabel(model.isSettingsExpanded ? "Hide settings" : "Show settings")
        }
        .animation(disclosureAnimation, value: model.isSettingsExpanded)
        .tint(mint)
        // Leaving cards keep their old place while the glass shrinks; keep them inside it.
        .clipShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
        .glassPanel(cornerRadius: 24)
        // The window is transparent and shadowless; this shadow follows the rounded glass, and the
        // margin keeps it from being clipped. StatusPanelController offsets the window by the margin.
        .shadow(color: .black.opacity(0.28), radius: 18, y: 8)
        // Status and monitor changes arrive without a transaction. Animate them here, outside the
        // glass, so the glass and its shadow resize on the same curve as the cards inside.
        .animation(disclosureAnimation, value: model.status)
        .animation(disclosureAnimation, value: model.message)
        .animation(disclosureAnimation, value: model.monitors)
        .animation(disclosureAnimation, value: model.g5)
        .animation(disclosureAnimation, value: model.loginNeedsApproval)
        .animation(disclosureAnimation, value: model.updatesAvailable)
        .padding(Self.shadowMargin)
        .fixedSize()
        // The window grows to the final size at once and shrinks on the disclosure curve. Keep the
        // content top-aligned so the glass animates downward from a fixed top edge.
        .onSizeChange(onSizeChange)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    static let shadowMargin: CGFloat = 28

    /// Abendrot's disclosure timing: motion.dur-base and ease-warm.
    private var disclosureAnimation: Animation? {
        reduceMotion ? nil : DisclosureMotion.animation
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(nsImage: NSApp.applicationIconImage)
                .resizable()
                .interpolation(.high)
                .frame(width: 30, height: 30)
            Text("LinkLite")
                .font(.system(size: 15, weight: .semibold))
            Spacer()
        }
        .padding(.horizontal, 4)
        .padding(.top, 2)
    }

    private var settings: some View {
        VStack(spacing: 0) {
            if let toggleOpenAtLogin = model.toggleOpenAtLogin {
                SettingRow(
                    symbol: "power",
                    title: "Open at login",
                    subtitle: model.loginNeedsApproval ? "Approve LinkLite in Login Items" : nil,
                    isOn: model.openAtLogin,
                    action: toggleOpenAtLogin
                )
            }
            if model.updatesAvailable {
                VStack(spacing: 0) {
                    if model.toggleOpenAtLogin != nil {
                        Divider().padding(.leading, 40).opacity(0.5)
                    }
                    SettingRow(
                        symbol: "arrow.down.circle",
                        title: "Automatic updates",
                        subtitle: nil,
                        isOn: model.automaticUpdates,
                        action: model.toggleAutomaticUpdates
                    )
                    UpdateRibbonButton(action: model.checkForUpdates)
                        .disabled(!model.canCheckForUpdates)
                        .padding(.leading, 40)
                        .padding(.trailing, 10)
                        .padding(.top, 2)
                        .padding(.bottom, 10)
                }
                .transition(DisclosureMotion.reveal)
            }
        }
        .padding(.vertical, 4)
        .card()
    }

    private var footer: some View {
        HStack(spacing: 12) {
            FooterIconButton(title: "Quit LinkLite", symbol: "escape", action: model.quit)
                .keyboardShortcut("q", modifiers: .command)
            Spacer()
            Image(systemName: "chevron.down")
                .font(.system(size: 13, weight: .medium))
                .rotationEffect(.degrees(model.isSettingsExpanded ? 180 : 0))
                .foregroundStyle(.secondary)
                .frame(width: 28, height: 28)
                .accessibilityHidden(true)
        }
    }
}

// MARK: - Status

private struct StatusCard: View {
    @ObservedObject var model: PanelModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// One breath drives both the light and the title, so they rise and fall together.
    @State private var breathe = false

    var body: some View {
        HStack(spacing: 12) {
            StatusOrb(color: color, breath: breath)
            VStack(alignment: .leading, spacing: 2) {
                // Fades with the light's breath; its size stays put.
                Text(title)
                    .font(.system(size: 13, weight: .semibold))
                    .opacity(0.8 + 0.2 * breath)
                    // Status changes reach the breath without animation, as the light's do.
                    .animation(nil, value: model.status)
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(model.status == .g5 ? nil : 2)
                        .fixedSize(horizontal: false, vertical: true)
                        .transition(.opacity)
                }
            }
            Spacer(minLength: 0)
            if model.status == .needsPermission {
                Button("Allow", action: model.openScreenRecordingSettings)
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .transition(.opacity)
            } else if case .failed = model.g5 {
                Button("Retry", action: model.retryG5)
                    .controlSize(.small)
            }
        }
        .padding(12)
        .card()
        .onAppear { animate() }
        .onChange(of: pulsing) { _ in animate() }
    }

    private func animate() {
        breathe = false
        guard pulsing, !reduceMotion else { return }
        withAnimation(.easeInOut(duration: 1.8).repeatForever(autoreverses: true)) { breathe = true }
    }

    private var title: String {
        switch model.status {
        case .starting: "Starting"
        case .searching: "Looking for your dock"
        case .connected: "Connected"
        case .retrying: "Reconnecting"
        case .needsPermission: "Screen Recording needed"
        case .g5: model.splitDock?.title ?? "Wide DisplayPort output"
        }
    }

    /// Only when there is something to say beyond the title.
    private var subtitle: String? {
        if let stopProblem = model.stopProblem {
            return stopProblem
        }
        switch model.status {
        case .connected:
            let count = model.monitors.count
            return count == 0 ? "No monitors on the dock yet"
                : "\(count) monitor\(count == 1 ? "" : "s") on your DisplayLink dock"
        case .needsPermission:
            return "LinkLite captures only the displays it creates for your dock."
        case .g5:
            switch model.g5 {
            case .absent: return nil
            case .disabled:
                return model.splitDock == nil
                    ? "Only turn this on if your dock sends a different half of 3840 × 1080 to each monitor."
                    : "Extended desktops are off."
            case .waiting: return "Waiting for both 1080p monitors."
            case .connecting: return "Setting up two desktops…"
            case .live: return "Two extended desktops"
            case .paused: return "Reconnecting displays…"
            case .failed(let message): return message
            }
        case .starting:
            return nil
        case .searching where model.message.isEmpty || model.message.hasPrefix("Looking for"):
            return nil
        case .searching, .retrying:
            // The engine's own words for anything unusual, such as the dock being in use elsewhere.
            return model.message.isEmpty ? nil : model.message
        }
    }

    private var color: Color {
        switch model.status {
        case .connected: mint
        case .g5: model.g5 == .live ? mint : .secondary
        case .needsPermission: .red
        case .starting, .searching, .retrying: .orange
        }
    }

    private var pulsing: Bool {
        if model.status == .g5 { return model.g5 == .connecting }
        return model.status != .connected && model.status != .needsPermission
    }

    /// 1 at the top of the breath (and whenever the light is steady), 0 at the bottom.
    private var breath: Double { pulsing && !breathe ? 0 : 1 }
}

/// A glowing status light. While LinkLite looks for the dock it breathes: the light and its halo
/// shrink and dim together, then swell back.
private struct StatusOrb: View {
    let color: Color
    /// 0 (exhaled) to 1 (full).
    let breath: Double

    var body: some View {
        ZStack {
            Circle()
                .fill(color.opacity(0.2))
                .frame(width: 30, height: 30)
                .scaleEffect(0.88 + 0.12 * breath)
                .opacity(0.65 + 0.35 * breath)
            core
                .frame(width: 11, height: 11)
                .scaleEffect(0.94 + 0.06 * breath)
                .shadow(color: color.opacity(0.45 + 0.25 * breath), radius: 5)
        }
        // The panel animates status changes, but the breath must keep taking them instantly so a
        // repeat-forever breath starts and stops cleanly. The colour changes whenever pulsing does.
        .animation(nil, value: color)
        .frame(width: 32, height: 32)
    }

    /// The system's gradient of the colour from macOS 13; a flat fill before that.
    @ViewBuilder private var core: some View {
        if #available(macOS 13.0, *) {
            Circle().fill(color.gradient)
        } else {
            Circle().fill(color)
        }
    }
}

// MARK: - Monitors

private struct MonitorCard: View {
    let monitor: PanelModel.Monitor
    let allowsRotation: Bool
    let setOrientation: (DisplayOrientation) -> Void

    /// The card's second line, or nil while a head waits for its identity: the wait needs more words than the
    /// line has room for, so the note under the card carries it and the pill marks the state. A problem is
    /// shown first, and a head with no stream running says it is starting, so nothing is shown as live
    /// without a stream.
    private var line: String? {
        if let problem = monitor.problem { return problem }
        if monitor.waiting { return nil }
        return monitor.capturing ? monitor.detail : "Starting capture…"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            card
            if monitor.waiting {
                note("Waiting for macOS to release this monitor's display.")
            }
            if monitor.orientation.swapsAxes {
                note("Portrait rebuilds this monitor's display, so macOS may move its windows.")
            }
            switch monitor.rotationScope {
            case .followsMonitor:
                EmptyView()
            case .perPortIdentical:
                note("Identical monitors keep their rotations per port. If two identical monitors swap ports, their rotations swap too.")
            case .perPortWithoutSerial:
                note("This monitor reports no serial number, so its rotation is kept per port. Moving it to another port changes its rotation.")
            }
        }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 10.5))
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 10)
            .accessibilityLabel(text)
    }

    private var card: some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(LinearGradient(colors: [Color(red: 0.16, green: 0.20, blue: 0.42),
                                                  Color(red: 0.09, green: 0.11, blue: 0.27)],
                                         startPoint: .top, endPoint: .bottom))
                Image(systemName: "display")
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(Color(red: 0.62, green: 0.90, blue: 0.77))
            }
            .frame(width: 34, height: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text(monitor.name)
                    .font(.system(size: 13, weight: .medium))
                    .lineLimit(1)
                if let line {
                    Text(line)
                        .font(.system(size: 11.5).monospacedDigit())
                        .foregroundStyle(monitor.problem == nil ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                        .lineLimit(1)
                }
            }
            // Fills the row itself rather than leaning on a Spacer: the menu and pill stay pinned
            // right and aligned across cards, and the detail line keeps the gap a Spacer would eat.
            .frame(maxWidth: .infinity, alignment: .leading)
            if allowsRotation {
                RotationMenu(monitorName: monitor.name, orientation: monitor.orientation, choose: setOrientation)
            }
            if monitor.waiting {
                Text("Waiting")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.secondary.opacity(0.14), in: Capsule())
            } else if monitor.problem != nil {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(.orange)
            } else if monitor.isLive {
                Text("Live")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(mint)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(mint.opacity(0.14), in: Capsule())
            } else {
                // Shown until the first usable frame. Nothing is claimed as live before the picture is flowing.
                Text("Starting")
                    .font(.system(size: 10.5, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(Color.secondary.opacity(0.14), in: Capsule())
            }
        }
        .padding(10)
        .card()
    }
}

/// Chooses a monitor's rotation (beta). The check mark marks the current choice.
private struct RotationMenu: View {
    let monitorName: String
    let orientation: DisplayOrientation
    let choose: (DisplayOrientation) -> Void

    var body: some View {
        Menu {
            ForEach(DisplayOrientation.allCases, id: \.self) { option in
                Button {
                    choose(option)
                } label: {
                    if option == orientation {
                        Label(option.title, systemImage: "checkmark")
                    } else {
                        Text(option.title)
                    }
                }
            }
        } label: {
            Label("\(orientation.rawValue)°", systemImage: "rotate.right")
                .font(.system(size: 11.5).monospacedDigit())
        }
        .buttonMenuStyle()
        .controlSize(.small)
        .fixedSize()
        .help("Rotation (beta) for \(monitorName)")
        .accessibilityLabel("Rotation (beta) for \(monitorName)")
        .accessibilityValue(orientation.title)
    }
}

extension DisplayOrientation {
    /// What the rotation menu offers. The angle names the monitor's clockwise turn, not the picture's.
    var title: String {
        switch self {
        case .standard: "Standard (0°)"
        case .turnedClockwise: "Turned clockwise (90°)"
        case .upsideDown: "Upside down (180°)"
        case .turnedCounterclockwise: "Turned counterclockwise (270°)"
        }
    }
}

// MARK: - Settings rows

private struct SettingRow: View {
    let symbol: String
    let title: String
    let subtitle: String?
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(.secondary)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(.system(size: 13))
                if let subtitle {
                    Text(subtitle)
                        .font(.system(size: 11))
                        .foregroundStyle(.secondary)
                        .transition(.opacity)
                }
            }
            Spacer(minLength: 8)
            Toggle(title, isOn: Binding(get: { isOn }, set: { _ in action() }))
                .toggleStyle(.switch)
                .controlSize(.small)
                .labelsHidden()
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 7)
        .contentShape(Rectangle())
    }
}

private struct UpdateRibbonButton: View {
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        if #available(macOS 14.0, *) {
            button(in: UnevenRoundedRectangle(
                topLeadingRadius: 3, bottomLeadingRadius: 8,
                bottomTrailingRadius: 8, topTrailingRadius: 3
            ))
        } else {
            button(in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
    }

    private func button<S: InsettableShape>(in shape: S) -> some View {
        Button(action: action) {
            Text("Check for Updates…")
                .font(.system(size: 13))
                .foregroundStyle(.primary.opacity(isEnabled ? (hovered ? 0.95 : 0.72) : 0.3))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 8)
                .background(
                    LinearGradient(
                        colors: [.primary.opacity(hovered && isEnabled ? 0.11 : 0.07),
                                 .primary.opacity(0.025)],
                        startPoint: .top, endPoint: .bottom
                    ),
                    in: shape
                )
                .overlay(shape.strokeBorder(.primary.opacity(0.07), lineWidth: 0.5))
                .overlay(alignment: .top) {
                    Rectangle().fill(.primary.opacity(0.12))
                        .frame(height: 0.5)
                        .padding(.horizontal, 4)
                }
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
    }
}

private struct FooterIconButton: View {
    let title: String
    let symbol: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .medium))
                .foregroundStyle(.primary.opacity(isEnabled ? (hovered ? 0.85 : 0.55) : 0.22))
                .frame(width: 28, height: 28)
                .background(.primary.opacity(hovered && isEnabled ? 0.08 : 0), in: Capsule())
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .help(title)
        .accessibilityLabel(title)
    }
}

// MARK: - Surfaces

private extension View {
    /// Calls `action` with this view's size, now and whenever it changes. `onGeometryChange` needs macOS 13.
    @ViewBuilder
    func onSizeChange(_ action: @escaping (CGSize) -> Void) -> some View {
        if #available(macOS 13.0, *) {
            onGeometryChange(for: CGSize.self) { $0.size } action: { action($0) }
        } else {
            background(GeometryReader { proxy in
                Color.clear.preference(key: SizePreference.self, value: proxy.size)
            })
            .onPreferenceChange(SizePreference.self) { action($0) }
        }
    }

    /// A bordered button that opens the menu. `.button` needs macOS 13.
    @ViewBuilder
    func buttonMenuStyle() -> some View {
        if #available(macOS 13.0, *) {
            menuStyle(.button)
        } else {
            menuStyle(.borderedButton)
        }
    }

    /// An inset card on the glass.
    func card() -> some View {
        background(.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(.primary.opacity(0.06), lineWidth: 0.5))
    }

    /// Liquid Glass on macOS 26; the translucent popover material before that, and a solid surface
    /// when Reduce Transparency is on.
    func glassPanel(cornerRadius: CGFloat) -> some View {
        modifier(GlassPanel(cornerRadius: cornerRadius))
    }
}

private struct GlassPanel: ViewModifier {
    let cornerRadius: CGFloat
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        if reduceTransparency {
            content.background(Color(nsColor: .windowBackgroundColor), in: shape)
        } else if #available(macOS 26.0, *) {
            content.glassEffect(.regular, in: shape)
        } else {
            content
                .background(VisualEffectBackground().clipShape(shape))
                .overlay(shape.strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
        }
    }
}

private struct VisualEffectBackground: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .popover
        view.blendingMode = .behindWindow
        view.state = .active
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}

private struct SizePreference: PreferenceKey {
    static let defaultValue = CGSize.zero

    static func reduce(value: inout CGSize, nextValue: () -> CGSize) {
        value = nextValue()
    }
}
