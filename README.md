<p align="center">
  <img src="docs/assets/logo.png" alt="LinkLite" width="160" height="160">
</p>

<h1 align="center">LinkLite</h1>

<p align="center">
  <strong>The lightweight DisplayLink alternative</strong><br>
  <br>
  Drive the monitors on your DisplayLink dock without DisplayLink Manager.<br>
  One small macOS menu-bar app. No login-window agent, no telemetry. Automatic updates.
  <br><br>
  <a href="#hp-usb-c-dock-g5-monitors-mirroring-on-mac">HP USB-C Dock G5 monitors mirroring on Mac?</a><br>
  Try two independent 1080p desktops over one USB-C cable. Experimental in <a href="https://github.com/matthewrball/linklite/releases">LinkLite 0.3.21</a> and later.<br>
  <a href="#dell-wd19-and-lenovo-thinkpad-40an-on-mac">Dell WD19 and Lenovo ThinkPad 40AN</a> ·
  <a href="#other-mst-docks-and-monitors-on-mac">Other MST docks and monitors</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--2.0-2FA77A" alt="GPL-2.0-or-later"></a>
  <img src="https://img.shields.io/badge/macOS-12.3%2B-2FA77A" alt="macOS 12.3 Monterey or later">
  <img src="https://img.shields.io/badge/Apple%20silicon-native-2FA77A" alt="Apple silicon">
  <a href="https://github.com/matthewrball/linklite/releases"><img src="https://img.shields.io/github/v/release/matthewrball/linklite?include_prereleases&color=2FA77A&label=release" alt="Latest release"></a>
  <a href="https://github.com/matthewrball/linklite/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/matthewrball/linklite/ci.yml?branch=main&label=CI" alt="CI"></a>
</p>

<p align="center">
  <sub>Signed and notarized releases · Open source · Built on the <a href="https://lwn.net/Articles/1090989/">Vino</a> DisplayLink protocol research</sub>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/benchmark-dark.png">
    <img src="docs/assets/benchmark-light.png" alt="74% less memory than DisplayLink Manager in the two-4K-monitor benchmark: 134 MB versus 513 MB. Whole-system GPU busy under motion was 15% versus 33%; LinkLite uses more CPU. Measured November 3, 2026 with LinkLite 0.2.0 and DisplayLink Manager 16.1.25, before the latest optimizations." width="760">
  </picture>
</p>

<p align="center">
  <sub>74% less memory in the historical LinkLite 0.2.0 benchmark with two 4K monitors—not re-measured for later releases. <a href="docs/BENCHMARK.md">Full benchmark, method, and CPU tradeoff →</a></sub>
</p>

---

**LinkLite** is a native macOS menu-bar app that talks to DisplayLink USB docks directly. For each monitor on the dock it creates a macOS display, sends only the parts of the screen that change, and lets the dock draw your mouse pointer. Tested on a Humanscale M/Connect 2 driving two 4K monitors at 60 Hz.

**Beta software.** See [Releases](https://github.com/matthewrball/linklite/releases) for published builds and the [engineering gates](docs/DEVELOPMENT.md#pre-10-qualification-matrix) for hardware checks still pending.

## HP USB-C Dock G5 monitors mirroring on Mac?

If both external monitors show the same picture but **System Settings → Displays** shows only one external screen, turning off mirroring in macOS won't separate them. The G5 normally uses DisplayPort Multi-Stream Transport (MST). On this setup the Mac sends one video stream and the dock repeats it.

**LinkLite gives each monitor its own 1920 × 1080 desktop at 60 Hz.** Drag a window from one monitor to the other, or put a different app full screen on each. Your MacBook stays a third display. Both monitors stay plugged into the G5.

**Experimental in LinkLite 0.3.21 and later.** Tested on an Apple M5 Pro MacBook Pro running macOS 26.6, an HP USB-C Dock G5 (dock firmware 1.0.13.0, Synaptics VMM5323 05.05.005) and two HP VH240a monitors. Automatic setup checks the G5 board, hub firmware, port pair and both monitor timings. This is **not general MST support for macOS**.

1. [Install LinkLite 0.3.21 or later](#install). Leave the MacBook open as your main display, with just the G5 connected for video. Start with the external display set to 1920 × 1080 at 60 Hz, not mirrored to the MacBook.
2. Open LinkLite and allow [Screen Recording](#why-does-linklite-need-screen-recording). LinkLite detects the pair automatically. Turn on **Open at login** to start it when you sign in.
3. Look for **LinkLite Left** and **LinkLite Right** above the laptop in Displays. If they're reversed, choose **Swap left and right** in LinkLite. Turn off **Extend G5 displays** or quit LinkLite to restore the original output.

You may also see **G5 Output** in Displays. Leave it in place: LinkLite sends the two desktops side by side over that one wide signal, and the dock's ViewXpand mode sends a different half to each monitor. No firmware update, DisplayLink Manager or second Mac cable is needed.

Choosing **Stop Sharing** in macOS turns off both desktops until you turn extension back on in LinkLite. If LinkLite can’t restore the original display when you quit, disconnect any second dock and choose **Retry**. Choosing **Quit Anyway** may leave the dock in split mode until you turn it off and on.

## Dell WD19 and Lenovo ThinkPad 40AN on Mac

**Experimental in LinkLite 0.3.21 and later.** If your two monitors mirror each other, LinkLite can try to switch these docks to two desktops automatically. **Neither model has been tested with LinkLite on physical hardware.** The automatic path targets these specific Synaptics hubs, not every dock with a similar name.

| Dock | Hub and board | Hub firmware |
| --- | --- | --- |
| Dell WD19 | VMM5331, 0103 | 05.06.03 or 05.03.10 |
| Lenovo ThinkPad Thunderbolt 3 Dock Gen 2 (40AN) | VMM5322, 0253 | 05.07.01 |

Follow the [G5 setup steps](#hp-usb-c-dock-g5-monitors-mirroring-on-mac) with your dock. Use two matching 1080p60 monitors on the dock's video ports. Keep the MacBook open as your main display, with one external 1920 × 1080 display at 60 Hz in macOS. Grant Screen Recording and reopen LinkLite. No separate dock utility is required.

LinkLite checks the USB device, DisplayPort branch, firmware, board, two connected outputs (TX0 and TX2), active dimensions and the dock's preferred timing. The Mac must expose DisplayPort AUX control. LinkLite tries a temporary split setting and a wide timing on the Mac. If the dock doesn't report separate left and right halves, LinkLite attempts to restore the original output instead of starting two desktops. Turn off **Extend WD19 displays** or **Extend 40AN displays** to opt out for that model. Quit to restore the previous output.

Independent [WD19](https://github.com/kksimp/wd19-split) and [40AN](https://github.com/TinkeringDao/auxpane) projects demonstrate the hardware split. LinkLite uses [DisplayPort AUX](https://github.com/fwupd/fwupd/blob/main/plugins/dell-dock/README.md) and a Mac timing override rather than a monitor replug or firmware event injection. Docks that need those extra steps may remain mirrored. [Report your setup](CONTRIBUTING.md#reporting-dock-compatibility) without serial numbers.

## Other MST docks and monitors on Mac

**Different monitors on the G5?** The two monitors can be different makes or sizes. Both must report the same standard 1920 × 1080 progressive, 60 Hz preferred timing and distinct display information (EDIDs). Selecting 1080p on a 4K monitor isn't enough. The HP VH240a pair is the hardware-tested combination. Other pairs are experimental.

**Different dock?** LinkLite can turn an existing side-by-side signal into two Mac desktops. The dock must report two connected monitors and offer macOS a single **3840 × 1080 at 60 Hz** mode at 1× scale. With the MacBook open as the main display and only that dock connected for video:

1. Confirm the dock sends the left and right halves of the wide picture to different monitors. This is sometimes called *span* or *ViewXpand* mode.
2. Open LinkLite and turn on **Use two desktops** under **Wide DisplayPort output**. LinkLite remembers this choice for that display. Turn it off to return to the original layout.

This manual option sends no vendor commands. It can't unlock a mirrored-only dock outside the automatic profiles above.

[Report a working or unsupported setup](CONTRIBUTING.md#reporting-dock-compatibility) with the dock model, firmware, connected ports, monitor models and modes macOS offers. Don't include serial numbers.

## Install

1. Download `LinkLite-<version>.dmg` from [Releases](https://github.com/matthewrball/linklite/releases), open it, and drag **LinkLite** into Applications.
2. Quit DisplayLink Manager (menu-bar icon › Quit). Only one app can drive the dock at a time.
3. Open LinkLite and allow **Screen & System Audio Recording** when asked ([why?](#why-does-linklite-need-screen-recording)), then quit and reopen it from its menu-bar icon.
4. Your monitors light up within a few seconds. Turn on **Open at Login** from the menu-bar icon (macOS 13 or later; on macOS 12, add LinkLite under System Preferences › Users & Groups › Login Items).

Requires macOS 12.3 Monterey or later on Apple silicon. DisplayLink docks need a USB 3 (5 Gbps) connection. The experimental split-display setups above use DisplayPort instead.

## Why LinkLite

- **Light on your Mac.** A native Swift app and Rust display engine, without a bundled browser runtime. The [real-dock benchmark](docs/BENCHMARK.md) records the memory, GPU, and CPU tradeoffs.
- **A clean picture.** Native 4K60 on the tested dock, sharp HiDPI "looks like" resolutions, and changed areas re-sent to every dock frame buffer once the screen settles.
- **The dock draws the pointer.** Moving the mouse sends a few bytes of position data instead of re-encoding the screen around it.
- **Nothing extra running.** No kernel extension, no login-window agent, no always-running driver helper.
- **Recovers on its own.** Monitors switched on after LinkLite starts are picked up, and displays recover after a dock reset or cable reconnection.
- **Stays up to date.** New releases download in the background; LinkLite asks before restarting to install them.
- **Private by construction.** No analytics or account. Network traffic is limited to update checks and downloads from GitHub. See [PRIVACY.md](PRIVACY.md).

## Latest optimizations

**Shipped in v0.3.7.** This refactor cuts avoidable work without changing the display pipeline or encoded output:

- The closed menu no longer keeps its status animation running.
- Capture, cursor, and strip-candidate buffers are reused; frame packing avoids duplicate copies.
- USB replies are bounded, with hardened descriptor parsing and transfer teardown.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/optimizations-dark.png">
    <img src="docs/assets/optimizations-light.png" alt="v0.3.7 hardware-free component checks: hidden searching-panel CPU decreased from 9.54% to 0.18%; packing 50 cached 4K frames took 119.2 ms instead of 204.1 ms. That synthetic full-frame case avoids about 40 MiB of duplicate copying and 16,200 temporary strip-body allocations, not retained RAM." width="760">
  </picture>
</p>

These are component checks, not new whole-app memory, display-frame-rate, or live-dock results. [Measurements and method](docs/BENCHMARK.md#hardware-free-optimization-checks--2026-11-04) · [Security boundaries](SECURITY.md#trust-boundaries)

## The real-dock benchmark

**Historical baseline, measured November 3, 2026—not a rerun after the new optimizations.** LinkLite 0.2.0 pre-release versus DisplayLink Manager 16.1.25: two 4K monitors, the same Apple M5 Pro Mac on macOS 26.6, and the same workload.

| | LinkLite | DisplayLink Manager |
|---|---|---|
| CPU, live desktop | 55% | **2%** |
| CPU, 60 fps motion | 338% | **20%** |

The tradeoff: DisplayLink Manager compresses video on the GPU; LinkLite compresses it on the CPU. In this benchmark LinkLite used less memory and less whole-system GPU under motion, but more CPU. These results have not been extrapolated to v0.3.7 or later. Method, per-run numbers, and raw data: [docs/BENCHMARK.md](docs/BENCHMARK.md).

## Compatibility

| | Status |
|---|---|
| Humanscale M/Connect 2 (DL-6xxx "Ridge") | Historically tested with two 4K60 monitors; v0.3.7+ hardware requalification pending |
| [Belkin INC007](docs/DEVELOPMENT.md#belkin-inc007) (`17e9:6000`, Ridge 12.4.24) | Tested on an M2 Max: HDMI Dell S2417DG at 2560×1440 and DisplayPort Dell U2412M at 1920×1200, both at 60 Hz |
| [HP USB-C Dock G5](#hp-usb-c-dock-g5-monitors-mirroring-on-mac) (VMM5323 05.05.005) | Experimental: two HP VH240a monitors, independent 1080p60 desktops |
| [Dell WD19 and Lenovo ThinkPad 40AN](#dell-wd19-and-lenovo-thinkpad-40an-on-mac) | Experimental: specific firmware and port pairs only, not hardware-tested |
| [Other DisplayPort MST docks](#other-mst-docks-and-monitors-on-mac) | Experimental, opt-in: requires an existing 3840 × 1080 hardware split across two monitors |
| Dell D6000 and other DL-6xxx docks | Same protocol family; not individually certified |
| DL-3xxx ("Ella") and DL-7400 ("Navarro") docks | Recognised by the protocol core; untested on macOS |
| Macs | Apple silicon, macOS 12.3 or later; Intel not supported |
| Protected (HDCP) video playback | Not supported |

macOS 12.3 is the minimum deployment target, not evidence of hardware or GUI testing on every supported macOS release. The recorded real-dock benchmark used macOS 26.6. See the [qualification matrix](docs/DEVELOPMENT.md#pre-10-qualification-matrix) for pending hardware and fresh-profile permission checks.

Tried LinkLite with another dock? Please [file a dock report](https://github.com/matthewrball/linklite/issues/new?template=dock_report.yml), whether it worked or not.

## How it works

The [G5](#hp-usb-c-dock-g5-monitors-mirroring-on-mac) uses a split DisplayPort signal. For DisplayLink hardware, the path is different:

```mermaid
flowchart LR
    A["macOS virtual display<br/>(one per monitor)"] --> B["ScreenCaptureKit<br/>changed areas only"]
    B --> C["Strip check<br/>64×16 tiles, keep only<br/>tiles that really changed"]
    C --> D["Wavelet encoder<br/>(DisplayLink codec)"]
    D --> E["Encrypted USB session<br/>HDCP 2.2 + AES"]
    E --> F["DisplayLink dock"]
    G["Mouse pointer"] --> E
```

The dock speaks DisplayLink's proprietary, encrypted protocol. LinkLite's engine (Rust) builds on the open-source [Vino](https://lwn.net/Articles/1090989/) work, which documented that protocol for Linux, and adds the macOS side (Swift): virtual displays, capture, pointer tracking, and the menu-bar app. Local changes to the vendored protocol core are listed in [`vendor/vino/UPSTREAM.md`](vendor/vino/UPSTREAM.md).

## FAQ

### Why does LinkLite need Screen Recording?

macOS has no public way for an app to provide a display: Apple offers no display driver framework, and display kernel extensions no longer work on Apple silicon. So every USB display product, DisplayLink Manager included, creates a virtual display and reads its pixels back with ScreenCaptureKit, which macOS puts behind the Screen Recording permission. LinkLite captures only the virtual displays it creates for your dock, never your built-in screen, and the pixels go nowhere but the USB dock.

### Is this made by DisplayLink or Synaptics?

No. LinkLite is an independent open-source project and is not affiliated with or endorsed by Synaptics or DisplayLink. DisplayLink is a trademark of Synaptics Incorporated, used here only to describe compatibility.

## Privacy and security

No analytics or telemetry. Update checks and downloads go to GitHub; your display pixels go to the USB dock, not a backend. Use a dock you trust to receive those pixels. Details in [PRIVACY.md](PRIVACY.md) and [SECURITY.md](SECURITY.md). Report vulnerabilities privately as described in the security policy.

## Credits

The DisplayLink protocol, HDCP session, and video codec come from [Vino](https://lwn.net/Articles/1090989/) by Mike Lothian and contributors ([source](https://github.com/cameron1729/Vino)), used under GPL-2.0-or-later.

The G5 work draws on the [fwupd Synaptics MST protocol](https://github.com/fwupd/fwupd/tree/main/plugins/synaptics-mst) and the ViewXpand experiments in [wd19-split](https://github.com/kksimp/wd19-split) and [auxpane](https://github.com/TinkeringDao/auxpane).

## License

[GPL-2.0-or-later](LICENSE) © 2026 Matthew Ball.
