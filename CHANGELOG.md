# Changelog

All notable changes to LinkLite are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added (experimental)

- Elgato Prompter support (the 1024 × 600 model, alongside the Prompter XL). It mirrors the picture for its glass by itself, so LinkLite sends it unmirrored. Tested on one Prompter.

### Changed

- A display too small to halve starts at its native size instead of HiDPI: the Prompter starts at 1024 × 600, not 512 × 300. Displays of 1280 × 720 and larger start as before.
- `LINKLITE_FIREFLY_MIRROR=1` now forces mirroring on, as `0` turns it off.

### Fixed

- After bursts of full-screen motion a Prompter could keep a stale picture until LinkLite reconnected, because the device memory filled up and no strip could move. Found on the Prompter; the Prompter XL uses the same code and has not been retested.

## [0.3.21] - 2026-12-12

### Added (experimental)

- Two independent 1080p60 desktops on the HP USB-C Dock G5 (VMM5323 05.05.005). LinkLite matches monitor timings rather than a specific brand, remembers left and right, and can restore the original output. Tested with two HP VH240a monitors.
- Experimental automatic setup for [specific Dell WD19 and Lenovo ThinkPad 40AN firmware](README.md#dell-wd19-and-lenovo-thinkpad-40an-on-mac). Neither dock has been physically tested with LinkLite. Each model remembers its own extension and left/right settings.
- **Use two desktops** on other DisplayPort docks that already split a 3840 × 1080, 60 Hz signal across two monitors. This is opt-in and doesn't enable general DisplayPort MST support.
- When one monitor leaves an enabled wide display, LinkLite keeps checking for its return even if macOS doesn't announce a new display.
- Choosing **Stop Sharing** in macOS turns off both split desktops until you enable them again. If the original display can't be restored at quit, LinkLite lets you retry before exiting.

## [0.3.20] - 2026-12-12

### Added (experimental)

- Elgato Prompter XL support. The Prompter XL is a DisplayLink Firefly monitor rather than a dock, and it takes pixels as memory-mapped strip lists rather than the stream other docks use. The picture is mirrored left to right for the prompter glass (`LINKLITE_FIREFLY_MIRROR=0` turns that off). Tested on one Prompter XL: the desktop, text and window drags display correctly, but motion is slower than under DisplayLink Manager.

## [0.3.19] - 2026-12-03

### Changed

- LinkLite now runs on macOS 12.3 Monterey and later, down from macOS 14. ScreenCaptureKit, which LinkLite captures with, needs 12.3. On macOS 12 the Open at Login switch is not shown, because the login-item service it uses needs macOS 13; add LinkLite under System Preferences › Users & Groups › Login Items instead. Not yet run on macOS 12 with a dock.

## [0.3.18] - 2026-11-15

### Fixed (beta, not run on a dock)

- Rotating monitors while two are attached is more reliable. A portrait display now has its own identity in macOS instead of reusing the landscape one, so macOS cannot apply the landscape display's saved mode, arrangement or mirroring to it, and a landscape↔portrait switch no longer re-creates the identity of a display macOS is still removing. Identical twin monitors get four distinct identities. Default-mode records written while the two shapes shared an identity are cleared once at launch, so each shape gets its default mode again. After upgrading, a portrait monitor is new to macOS once, so its arrangement and mode start fresh and windows on it may move.
- A screen capture start or stop that never returns no longer holds its monitor, or a rotation, for good. After 15 s a start is given up and retried, and the card says so. A stop is shown as unconfirmed and retried.

### Changed

- Rotated monitors send only the parts of the screen that changed, as unrotated monitors do, instead of every frame whole. Only those parts are rotated, and the rotation itself is about 5–9 times faster (a whole 4K frame turned 90°: 8.7 ms → 0.9–1.8 ms; a 1920×1080 video area: 8.7 ms → about 0.1 ms, measured offline on an M5 Pro). Frame rate on a dock has not been measured.
- After a captured frame cannot be used, the next frame is sent whole, so no changed area is left out of date. This applies to unrotated monitors too.

## [0.3.17] - 2026-11-13

### Security

- LinkLite will not capture the built-in display, or a dock display that is mirroring it. A monitor timing outside 480–5120 pixels and 1–240 Hz is not programmed and does not become a virtual display. Monitor names from the dock are reduced to printable ASCII.
- Updates stay on the built-in GitHub feed. A download must be an HTTPS GitHub release of `LinkLite-*.dmg` for this repository, at most 64 MiB; release notes are not fetched. A defaults override cannot redirect the feed.
- A USB device's kernel drivers are not detached until LinkLite has accepted it as a dock it drives. An oversize USB reply is discarded instead of being read past its buffer.
- Release builds are signed with hardened runtime and an entitlements file that grants no exceptions.

### Added (beta, not run on a dock)

- Monitor rotation: turn each dock monitor to 0°, 90°, 180° or 270° from its card in the menu-bar panel. Rotation is tested in software only. Rotated monitors send every frame whole, and no frame rate is promised for them. Windows may move when a monitor switches between landscape and portrait. See `docs/DISPLAY_ROTATION.md`.

### Fixed

- Beta fix for monitors whose EDIDs differ but report the same manufacturer, product and numeric serial number (some models ship a placeholder serial such as 0x01010101). LinkLite assigns distinct virtual identities and retains per-socket assignments across reconnects. This is software-tested but has not yet been verified with a dock. Identical monitors cannot be distinguished when moved between sockets, so settings may follow the socket rather than the physical panel.
- Monitors whose EDIDs are byte-for-byte identical are still not supported. The engine refuses the second socket before it is attached, because the dock's shared EDID handler can answer for the other socket's monitor, and that guard is unchanged.
- LinkLite holds its old virtual-display object until its capture stop is confirmed and serializes replacement captures on the same socket. macOS window-server teardown timing and real dock behavior remain unverified.
- A monitor waiting for macOS to release its identity now shows as "Waiting" in the panel, and that state is refreshed when the wait changes, including on retries.
- Screen Recording access that is regranted while a capture's old denial is still in flight no longer leaves the monitors blocked. Each check on activation or panel open now counts a confirmed grant, so the older denial is recognised as stale.

## [0.3.15] - 2026-11-08

### Changed

- Much lower CPU use during full-screen motion such as Exposé, desktop swipes, scrolling and video. Preparing, checking and compressing each frame now takes about a third of the processor time it did: in a benchmark of a 4K desktop scrolling at full speed, from about 41 ms to 14–15 ms of CPU per frame, and from about 11 ms to 4.5 ms end to end. Each frame is encoded exactly as before, byte for byte. Because frames are ready sooner, more of them can reach the dock during motion, still within the 100 MB/s video limit.

## [0.3.14] - 2026-11-06

### Fixed

- Warm-tint and gamma apps (such as Abendrot and other Night Shift-style utilities) now tint the dock monitors and their mouse pointer too. They change the display's colour table, which LinkLite previously ignored; it now applies each monitor's table itself.

## [0.3.13] - 2026-11-06

### Changed

- Smoother App Exposé, Mission Control and desktop swipes on dock monitors. Full-screen motion used to send every frame as a complete image three times over; it now sends each frame once and lets the remaining copies follow, as for any other change. Measured on two 4K monitors during Exposé and swipes, the busier monitor went from about 17 to 44 frames per second and the other from 22 to 29, while using less USB bandwidth.
- Both monitors now get an equal turn when they are busy at the same time; the first monitor previously went first three times out of four.
- Optional performance logging for diagnosing smoothness: `defaults write com.ball.linklite PerformanceLogging -bool true` (off by default).

## [0.3.12] - 2026-11-06

### Fixed

- After the displays sleep or the Mac locks, the dock monitors work again when you return. macOS stops all screen capture at display sleep, and LinkLite never restarted it, so the monitors kept showing the last frame and ignored clicks and typing ("Failed to find any displays or windows to capture"). LinkLite now restarts capture as soon as the Mac wakes or unlocks, and keeps retrying if capture stops for any other reason.

### Changed

- With Reduce Motion on, the menu-bar panel now opens and closes instantly instead of fading.
- The Automatic updates rows fade in and out with the panel's resize when update support changes, instead of snapping.

## [0.3.11] - 2026-11-06

### Changed

- LinkLite uses less power while displays sleep: it stops checking the pointer until they wake, then immediately puts the dock's pointer back where it belongs.
- The menu-bar panel moves more calmly. Settings fade in below the status card instead of sliding under it, monitors and status details fade in and out while the panel resizes smoothly around them, and the panel's window is trimmed only after a collapse has finished. With Reduce Motion on, these changes happen instantly.

## [0.3.10] - 2026-11-06

### Fixed

- During screenshot selection (⇧⌘4, ⇧⌘5) the pointer on dock monitors no longer freezes, and the crosshair now appears. macOS stops delivering pointer events to other apps while it holds the pointer, so LinkLite now also polls the pointer and follows it at display rate whenever events go quiet. The same polling picks up pointer shape changes that happen without movement.

## [0.3.9] - 2026-11-05

### Fixed

- Expanding settings no longer pushes the menu-bar panel's header down for a moment. The panel's content stays pinned to its top edge and the glass grows downward from it, including during rapid reversals.

## [0.3.8] - 2026-11-05

### Changed

- Require an explicit public or candidate release channel, Developer ID signing, accepted notarization, and a Sparkle signing key that matches the built app. Candidate packages and feeds are isolated from public artifacts.
- Reject public packages that reuse a published build number, short version, or DMG URL, so a build-only version bump cannot replace already released bytes.
- Exercise release failure handling and app-bundle/license packaging in CI, with a stable required-check name and a Node 24 checkout action.
- Add release/recovery procedures and measurable pre-1.0 hardware, upgrade, compatibility, and performance gates. Separate the historically tested dock from unqualified device families and OS versions.
- Smooth the settings disclosure with matching chevron and native-window easing. Keep the panel's top edge anchored while expanding or collapsing, including rapid reversals, and honor Reduce Motion.

## [0.3.7] - 2026-11-04

### Changed

- Quieter menu-bar controls: Quit is an icon, settings expand with an animated chevron, and Check for Updates sits beneath Automatic updates in a beveled strip. Keyboard shortcuts and update behavior are unchanged.
- Release the panel's SwiftUI view tree after dismissal so its status pulse does not continue consuming CPU while hidden.
- Reuse capture damage, strip-candidate, and cursor-image buffers; pack cached video strips and USB transfers without redundant full-body copies.
- Build with locked dependency versions and select the rustup compiler consistently, avoiding Homebrew standard-library deployment-target mismatches.
- The README leads with the measured memory saving versus DisplayLink Manager, with updated light/dark graphics and a separate component-optimization section.
- Bundle project and third-party license notices in the app and publish a separate, commit-pinned source archive with locked dependency sources.

### Fixed

- CI selects Xcode 26.2 instead of the macOS 15 runner's default Xcode 16.4, which cannot compile the Liquid Glass APIs. The app's macOS 14 deployment target is unchanged.
- Keep cancelled USB transfers alive until their callbacks finish, instead of freeing callback-owned memory after a timeout.
- Bound queued USB replies and fail the session on overflow instead of allowing unbounded memory growth.
- Backport native libusb descriptor fixes for CVE-2026-23679 and CVE-2026-47104, with sanitizer regressions.
- Check frame-buffer arithmetic and descriptor lengths before reading memory; preserve the distinction between unknown and empty capture damage.
- Reject unsuccessful notarization and malformed update feeds; stage feed changes atomically. CI actions are pinned and checkout credentials are not retained.

## [0.3.6] - 2026-11-04

### Changed

- The status title's fade is a little deeper, so it reads as breathing with the light.

## [0.3.5] - 2026-11-04

### Changed

- The status title fades gently with the light instead of also changing size.

## [0.3.4] - 2026-11-04

### Changed

- A calmer status light: while LinkLite looks for the dock, the light and its title breathe more slowly and more subtly.

## [0.3.3] - 2026-11-04

### Fixed

- The status light and its title now breathe in step while LinkLite looks for the dock: both shrink and dim together, then swell back.

## [0.3.2] - 2026-11-04

### Changed

- The menu-bar menu is now a Liquid Glass panel (a translucent material before macOS 26): a status light that breathes with its title while LinkLite looks for the dock, a card for each monitor with its resolution and refresh rate, switches for Open at login and Automatic updates, and Check for Updates and Quit (⌘Q). Esc or a click elsewhere closes it.

## [0.3.1] - 2026-11-04

### Changed

- LinkLite now ships as a disk image: open it and drag LinkLite into Applications. Updates arrive as the same signed, notarized disk image.

## [0.3.0] - 2026-11-03

### Added

- Automatic updates. LinkLite checks this repository's releases when it starts and once a day, downloads new versions in the background, verifies their signature, and asks before installing; if you choose Later, the update installs the next time LinkLite quits. **Check for Updates…** and **Download Updates Automatically** are in the menu-bar menu. Updates use [Sparkle](https://sparkle-project.org); see [PRIVACY.md](PRIVACY.md) for what the update check sends.

### Changed

- The app is 3.9 MB, up from 2.6 MB, for the updater.

## [0.2.0] - 2026-11-03

### Changed

- Renamed to **LinkLite**. The app is now `LinkLite.app` with the bundle identifier `com.ball.linklite`, so macOS treats it as a new app: grant Screen & System Audio Recording again, turn **Open at Login** back on, and delete the old **DisplayLink Lite** from Applications.
- Much lower CPU and GPU use on an everyday desktop. macOS often reports a much larger changed area than really changed (a whole terminal window for a blinking cursor); LinkLite now checks each 64x16 strip's pixels and converts and sends only the strips that actually changed. Measured on two 4K monitors: CPU on a live desktop down from about 116% to about 50%, and the GPU now about half as busy as with DisplayLink Manager under heavy motion. See [docs/BENCHMARK.md](docs/BENCHMARK.md).

### Added

- App icon.
- Published benchmark against DisplayLink Manager, with the scripts and raw data to reproduce it.

## [0.1.0] - 2026-11-03

First tester build, released as **DisplayLink Lite**.

### Added

- Drives both monitors on a DL-6xxx ("Ridge") dock at their native resolution: tested with two 3840x2160 @ 60 Hz monitors on a Humanscale M/Connect 2.
- Menu-bar app showing dock status and the attached monitors, with a shortcut to the Screen Recording settings and **Open at Login**.
- Hardware cursor: the dock draws the mouse pointer itself, so moving it sends a few bytes instead of redrawing the screen.
- Sends only the parts of the screen that change, using the changed areas macOS reports; a still desktop sends nothing.
- New monitors default to a sharp HiDPI "looks like" resolution (1920x1080 on a 4K panel) the first time they are seen. Resolutions you choose afterwards are kept.
- Monitors switched on after the app starts are detected and lit.
- Rides out a dock reset without moving your windows: the same monitor coming back reuses its virtual display.
- Display sleep and wake turn the dock's monitors off and on with your Mac's displays.
- A still screen stays clean, with no stale boxes or flickering patches: changed areas get a follow-up pass once the screen settles, and frames cycle through all three of the dock's buffers.
- Heavy motion (for example App Exposé on two 4K monitors) does not reset the dock: video across both monitors is held to 100 MB/s.

[0.3.21]: https://github.com/matthewrball/linklite/compare/v0.3.20...v0.3.21
[0.3.20]: https://github.com/matthewrball/linklite/compare/v0.3.19...v0.3.20
[0.3.19]: https://github.com/matthewrball/linklite/compare/v0.3.18...v0.3.19
[0.3.18]: https://github.com/matthewrball/linklite/compare/v0.3.17...v0.3.18
[0.3.17]: https://github.com/matthewrball/linklite/compare/v0.3.15...v0.3.17
[0.3.15]: https://github.com/matthewrball/linklite/compare/v0.3.14...v0.3.15
[0.3.14]: https://github.com/matthewrball/linklite/compare/v0.3.13...v0.3.14
[0.3.13]: https://github.com/matthewrball/linklite/compare/v0.3.12...v0.3.13
[0.3.12]: https://github.com/matthewrball/linklite/compare/v0.3.11...v0.3.12
[0.3.11]: https://github.com/matthewrball/linklite/compare/v0.3.10...v0.3.11
[0.3.10]: https://github.com/matthewrball/linklite/compare/v0.3.9...v0.3.10
[0.3.9]: https://github.com/matthewrball/linklite/compare/v0.3.8...v0.3.9
[0.3.8]: https://github.com/matthewrball/linklite/compare/v0.3.7...v0.3.8
[0.3.7]: https://github.com/matthewrball/linklite/compare/v0.3.6...v0.3.7
[0.3.6]: https://github.com/matthewrball/linklite/compare/v0.3.5...v0.3.6
[0.3.5]: https://github.com/matthewrball/linklite/compare/v0.3.4...v0.3.5
[0.3.4]: https://github.com/matthewrball/linklite/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/matthewrball/linklite/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/matthewrball/linklite/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/matthewrball/linklite/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/matthewrball/linklite/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/matthewrball/linklite/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/matthewrball/linklite/releases/tag/v0.1.0
