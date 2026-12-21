<div align="center">

<img src="assets/images/icon.png" alt="SeasonCat" width="88">

# SeasonCat

A multi-platform proxy client on the Concord core, with a lean interface and a cat on the icon.

**English** · [简体中文](README_zh_CN.md)

[![Release](https://img.shields.io/github/v/release/koko123as/LineCat?style=flat-square&label=release)](https://github.com/koko123as/LineCat/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/koko123as/LineCat/total?style=flat-square&logo=github)](https://github.com/koko123as/LineCat/releases)
[![License](https://img.shields.io/github/license/koko123as/LineCat?style=flat-square)](LICENSE)

[Download](#download) · [Changelog](CHANGELOG.md) · [Build from source](#build-from-source)

</div>

## About

SeasonCat runs your subscription profiles through the Concord core on Android, Windows, macOS and Linux. It keeps the
screens you use every day simple and puts what you want to know, where your traffic leaves from, on the dashboard.

## Highlights

- **Your exit at a glance.** The dashboard status card shows the exit IP with a small round flag of the exit country
  and its country code in a chip beneath it, next to chips for the IP type (data center, home, mobile or office) and
  its quality.
- **Proxies page the way you left it.** The ⚡ delay test sits beside search at every window size, and the ⋮ menu opens
  with Scroll to selected. Pulling down on a phone still runs the delay test too.
- **A quieter interface.** No disclaimer screen, no liquid glass setting, and no contributors or Telegram section on
  the About page. The bottom dock is flat, with no shadow or bounce, switches on tap and can float or sit fixed.
  Prerelease builds carry no PRE corner badge.
- **The SeasonCat cat** on the app, launcher, splash screen and tray icons.
- **Android touches.** The app is `season.us.ci.cat`; its Quick Settings tile follows starting and stopping in the app
  right away, and Tasker-style apps can start, stop or toggle it (see [Usage](#usage)).

## Download

Every build is on [GitHub Releases](https://github.com/koko123as/LineCat/releases/latest). Files are named
`SeasonCat-<version>-<platform>-<arch>…`.

| Platform | Files |
| --- | --- |
| Android | `android-arm64.apk` (most phones), `android-armv7.apk`, `android-amd64.apk` |
| Windows | `windows-amd64-setup.exe` or `windows-amd64-portable.zip`; `arm64` builds for ARM laptops |
| macOS 12 and later | `macos-arm64.dmg` (Apple Silicon), `macos-amd64.dmg` (Intel) |
| Linux | `.deb`, `.rpm` and `.AppImage`, each for `amd64` and `arm64` |

`SeasonCat-<version>-SHA256SUMS` lists the checksum of every file.

**macOS first launch.** The app is not notarized, so macOS refuses to open it the first time. After dragging it to
Applications, run `xattr -dr com.apple.quarantine /Applications/SeasonCat*.app`, or choose Open Anyway under System
Settings > Privacy & Security.

## Usage

**Import a profile from a link.** Opening a link in this form imports the subscription into SeasonCat. The
`clashmeta://` and `seasoncat://` schemes work the same way.

```text
clash://install-config?url=<URL-encoded subscription link>
```

**Automate on Android.** Tasker, MacroDroid and similar apps can start, stop or toggle the proxy by starting an
activity with one of these actions:

```text
season.us.ci.cat.action.START
season.us.ci.cat.action.STOP
season.us.ci.cat.action.TOGGLE
```

From a computer, the same works over adb:

```bash
adb shell am start -a season.us.ci.cat.action.TOGGLE
```

## Build from source

You need [Flutter](https://docs.flutter.dev/get-started/install) 3.50 (CI builds with 3.50.3),
[Go](https://go.dev/dl/) 1.27 and [Rust](https://rustup.rs/) installed through rustup. Each desktop platform builds on
its own host; Android builds anywhere.

```bash
git clone --recursive https://github.com/koko123as/LineCat.git
cd LineCat
flutter pub get
dart run tool/package.dart android   # or windows, macos, linux
```

Packages land in `dist/`. The Go core and the Rust libraries are compiled as part of the build.

| Platform | Also needed |
| --- | --- |
| Android | Android SDK with the NDK. Add `--arch arm64` to build a single ABI. |
| Windows | GCC (MinGW-w64) for the core and [Inno Setup](https://jrsoftware.org/isinfo.php) 6 for the installer. |
| macOS | Xcode and Node.js. The script installs `appdmg` through npm. |
| Linux | Debian or Ubuntu. The script installs the build packages with apt and downloads `appimagetool`. |

Run `dart run tool/package.dart --help` for the other options.

## For developers

[SEASONCAT_VS_FLCLASH.md](SEASONCAT_VS_FLCLASH.md) maps every place SeasonCat differs from upstream, for use when
syncing. Bugs and requests go to [GitHub Issues](https://github.com/koko123as/LineCat/issues).

## Acknowledgments

SeasonCat is based on [FlClash](https://github.com/concord-net/FlClash).

## License

SeasonCat is released under the [GPL-3.0 license](LICENSE).
