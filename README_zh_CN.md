<div align="center">

<img src="assets/images/icon.png" alt="SeasonCat" width="88">

# SeasonCat

基于 Concord 内核的多平台代理客户端，界面简洁，图标是一只猫。

[English](README.md) · **简体中文**

[![Release](https://img.shields.io/github/v/release/koko123as/LineCat?style=flat-square&label=release)](https://github.com/koko123as/LineCat/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/koko123as/LineCat/total?style=flat-square&logo=github)](https://github.com/koko123as/LineCat/releases)
[![License](https://img.shields.io/github/license/koko123as/LineCat?style=flat-square)](LICENSE)

[下载](#下载) · [更新日志](CHANGELOG.md) · [从源码构建](#从源码构建)

</div>

## 简介

SeasonCat 在 Android、Windows、macOS 和 Linux 上用 Concord 内核运行你的订阅配置。日常用到的页面保持简洁，最想知道的信息（流量从哪里出去）直接放在仪表盘上。

## 特色

- **出口一目了然。** 仪表盘状态卡显示出口 IP，配一面小圆形出口国家国旗，国旗下方是国家代码胶囊，旁边是 IP 类型（机房、住宅、移动网络或商业）和 IP 质量胶囊。
- **代理页保持原样。** 在任何窗口宽度下，⚡ 延迟测试都在搜索旁边；⋮ 菜单第一项是“滚动到已选”。手机上下拉同样可以测延迟。
- **更清爽的界面。** 没有免责声明页，没有液态玻璃设置，关于页没有贡献者和 Telegram 区。底栏是平面样式，无阴影、无弹性动画，点击切换，可选悬浮或固定。预发布版不显示 PRE 角标。
- **SeasonCat 猫图标**，用于应用、启动器、启动屏和托盘图标。
- **Android 细节。** 包名为 `season.us.ci.cat`；快捷设置磁贴与应用内的启动、停止实时同步；Tasker 等应用可以启动、停止或切换代理（见[使用](#使用)）。

## 下载

所有安装包都在 [GitHub Releases](https://github.com/koko123as/LineCat/releases/latest)。文件名格式为 `SeasonCat-<版本>-<平台>-<架构>…`。

| 平台 | 文件 |
| --- | --- |
| Android | `android-arm64.apk`（绝大多数手机）、`android-armv7.apk`、`android-amd64.apk` |
| Windows | `windows-amd64-setup.exe` 或 `windows-amd64-portable.zip`；ARM 笔记本选 `arm64` 版本 |
| macOS 12 及以上 | `macos-arm64.dmg`（Apple Silicon）、`macos-amd64.dmg`（Intel） |
| Linux | `.deb`、`.rpm` 和 `.AppImage`，各有 `amd64` 与 `arm64` |

`SeasonCat-<版本>-SHA256SUMS` 列出了每个文件的校验和。

**macOS 首次打开。** 应用未经 Apple 公证，macOS 第一次会拒绝打开。拖进“应用程序”后运行 `xattr -dr com.apple.quarantine /Applications/SeasonCat*.app`，或在“系统设置 > 隐私与安全性”里点“仍要打开”。

## 使用

**通过链接导入配置。** 打开下面格式的链接，即可把订阅导入 SeasonCat。`clashmeta://` 和 `seasoncat://` 开头的链接同样可用。

```text
clash://install-config?url=<经过 URL 编码的订阅链接>
```

**Android 自动化。** Tasker、MacroDroid 等应用可以用下面的 Action 启动 Activity，从而启动、停止或切换代理：

```text
season.us.ci.cat.action.START
season.us.ci.cat.action.STOP
season.us.ci.cat.action.TOGGLE
```

在电脑上也可以通过 adb 触发：

```bash
adb shell am start -a season.us.ci.cat.action.TOGGLE
```

## 从源码构建

需要 [Flutter](https://docs.flutter.dev/get-started/install) 3.50（CI 使用 3.50.3）、[Go](https://go.dev/dl/) 1.27，以及通过 rustup 安装的 [Rust](https://rustup.rs/)。桌面端需要在对应系统上构建，Android 在任意系统上都能构建。

```bash
git clone --recursive https://github.com/koko123as/LineCat.git
cd LineCat
flutter pub get
dart run tool/package.dart android   # 或 windows、macos、linux
```

安装包输出到 `dist/`。Go 内核和 Rust 库会在构建过程中一并编译。

| 平台 | 额外依赖 |
| --- | --- |
| Android | 带 NDK 的 Android SDK。加上 `--arch arm64` 可以只构建单个 ABI。 |
| Windows | 编译内核用的 GCC（MinGW-w64），以及打包安装程序用的 [Inno Setup](https://jrsoftware.org/isinfo.php) 6。 |
| macOS | Xcode 与 Node.js。脚本会通过 npm 安装 `appdmg`。 |
| Linux | Debian 或 Ubuntu。脚本会用 apt 安装构建所需的软件包，并下载 `appimagetool`。 |

其余选项可以运行 `dart run tool/package.dart --help` 查看。

## 开发者

[SEASONCAT_VS_FLCLASH.md](SEASONCAT_VS_FLCLASH.md) 列出了 SeasonCat 与上游的全部差异，供同步上游时对照。Bug 与功能建议请提交到 [GitHub Issues](https://github.com/koko123as/LineCat/issues)。

## 致谢

SeasonCat 基于 [FlClash](https://github.com/concord-net/FlClash) 开发。

## 许可证

SeasonCat 以 [GPL-3.0 协议](LICENSE)发布。
