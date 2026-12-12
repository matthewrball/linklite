# Privacy Policy

_Last updated: December 12, 2026 · Applies to the LinkLite macOS application._

LinkLite is a free, open-source macOS app. It has no account system, analytics SDK, advertising, crash reporter, or telemetry. Its only network connections are update checks and downloads from GitHub. It does not send your settings, display information, usage statistics, or screen contents to its maintainer or to anyone else.

## Network access

Only for updates. LinkLite uses [Sparkle](https://sparkle-project.org) to check for new versions when it starts and once a day after that:

- It downloads the update feed, `https://raw.githubusercontent.com/matthewrball/linklite/main/appcast.xml`, from GitHub.
- When the feed lists a newer version, it downloads that release's disk image from GitHub Releases, authenticates it before extraction, and asks before installing it. Official releases are EdDSA-signed with the key built into the app and signed with the maintainer's Apple Developer ID. Sparkle also allows same-Developer-ID validation for update-key rotation. The app refuses a download whose URL is not an HTTPS GitHub release asset for this repository.

These are plain HTTPS requests. Like any web request they reveal your IP address to GitHub, and they identify the app as LinkLite and its version and the Sparkle version in the `User-Agent` header. LinkLite does not send Sparkle's optional system profile (Mac model, macOS version, CPU), and the maintainer receives nothing: GitHub serves the files, under [GitHub's privacy statement](https://docs.github.com/site-policy/privacy-policies/github-general-privacy-statement).

To turn update checks off, expand settings with the chevron in the menu-bar panel and switch off **Automatic updates**. **Check for Updates…**, directly beneath it, still works on demand.

Many docks also contain an Ethernet adapter. LinkLite sends no traffic through it.

## Screen Recording permission

macOS has no public way for an app to provide a display, so LinkLite creates a virtual display for each monitor on the dock and reads its pixels back with ScreenCaptureKit, which macOS gates behind the Screen Recording permission. DisplayLink Manager works the same way.

For automatic split displays, LinkLite checks the dock model, firmware, connected ports and timing. On an HP USB-C Dock G5 it also reads both monitor descriptions. On a Dell WD19 or Lenovo 40AN it reads the display information the dock sends to the Mac. The manual wide-display option checks the connected monitor count. LinkLite combines the two virtual desktops locally into one DisplayPort signal for the dock to split. It doesn't capture the combined output or save frames to disk.

LinkLite uses that permission only to capture the virtual displays it created for the dock. It asks macOS for the list of displays only to find its own, and never captures your built-in screen, other monitors, or individual windows. On DisplayLink hardware, captured pixels are compressed in memory and sent to the dock over USB. They are never written to disk or sent anywhere else.

For split displays, choosing **Stop Sharing** in macOS turns off both desktops. They stay off until you turn extension back on in LinkLite for that dock model or wide display.

## Data kept on your Mac

LinkLite stores its settings in its preferences (`UserDefaults`, domain `com.ball.linklite`):

- `DisableG5Extension` and `SwapG5Outputs`, with separate `WD19` and `40AN` versions: whether you turned off extension or swapped the outputs for each dock model.
- `ExtendSpan` and `SwapSpan`, keyed by the macOS display UUID: your opt-in and left/right choice for each other wide display.
- `ConfiguredMonitors`: a list of monitor identities, each made of the monitor's vendor ID, product code, and serial number as reported in its EDID (or a hash of the serial text, for monitors that report their serial only as text). LinkLite applies its default "looks like" resolution to a monitor the first time it sees it and records the monitor here, so a resolution you choose later in System Settings is not overwritten.
- `DisplayIdentityRecords`: for monitors whose EDIDs report the same identity, which dock socket owns that identity, which identities were seen twice, and the serial number derived for each socket. It holds only identity values and dock socket numbers: no monitor names, EDID contents or settings.
- Sparkle's update state, under keys starting with `SU`: when it last checked, whether updates download automatically, and a random number Sparkle uses locally to stagger phased rollouts. None of it is sent anywhere.

Downloaded updates are kept in `~/Library/Caches/com.ball.linklite` until they are installed.

Like any connected monitor, the virtual displays carry their monitor's name, vendor, product, and serial number, so macOS can remember their arrangement and resolution in its own display preferences.

If you turn on **Open at Login**, macOS records LinkLite as a login item. You can review it in System Settings › General › Login Items.

## Logs

LinkLite writes diagnostic messages to the macOS unified log under the subsystem `com.ball.linklite`: dock and engine status, monitor model names and resolutions, display IDs, and errors. These logs stay on your Mac, are managed by macOS, and are only shared if you choose to attach them to a bug report. To view them:

```sh
log show --predicate 'subsystem == "com.ball.linklite"' --last 10m
```

## Removing local data

Quit LinkLite and move it to the Trash. To also remove its settings, run:

```sh
defaults delete com.ball.linklite
```

Builds released as "DisplayLink Lite" (0.1.0) used the domain `com.ball.displaylink-lite` instead. To withdraw the Screen Recording permission, remove LinkLite in System Settings › Privacy & Security › Screen & System Audio Recording.

## Website waitlist and donations

_Last updated: November 14, 2026._

The optional LinkLite waitlist collects the email address you submit and the website page or campaign source associated with the form. Cloudflare processes the form and waitlist database, and verifies requests with Turnstile. Rate limiting uses a keyed hash of your IP address; the waitlist itself stores your email and source. Resend processes the address when sending waitlist email and notifications. These services handle data under their own privacy terms.

The waitlist is used for LinkLite updates, not advertising or selling personal information. You can request removal of your address using the private contact route below.

For a Bitcoin or Lightning donation, your browser contacts Strike to obtain payment details. Opening a wallet hands the request to Cash App or BlueWallet. Those providers and your wallet handle the payment; LinkLite does not collect your wallet credentials or financial account information.

## Changes and contact

Material changes to data handling will be documented here before release. Questions can be opened as an issue on [GitHub](https://github.com/matthewrball/linklite). Sensitive privacy concerns can use GitHub's private vulnerability reporting under the repository's Security tab.
