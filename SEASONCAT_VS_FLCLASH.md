# SeasonCat ↔ FlClash 上游差异地图（截至上游 `v0.9.7`）

> 面向开发者。目的：以后同步上游时，不用再全仓搜索差异，按本文逐项处理即可。
> 本文只陈述 diff 中能看到的事实；凡是推测会标注 **（推测）**。

---

## 1. 概览

| 项 | 值 |
|---|---|
| 上游仓库 | `concord-net/FlClash`（remote `up`；原 `chen08209/FlClash`） |
| 上游基点 | tag `v0.9.7` = `d488ab617865816df06690b39a98f5a14c9b7f46`（2026-12-21 02:50 +0800，`chore(release): keep v0.9.7 notes focused on changes since v0.9.6`） |
| SeasonCat 仓库 | `koko123as/LineCat`（remote `origin`） |
| SeasonCat 对比点 | `origin/main` = `658aa879d629769caa164d4e5d7cb67c27db5b00`（2026-12-21，即 SeasonCat release `v0.9.7` 的 tag 所在提交）。其中 PR #45（`sync/flclash-v0.9.7` 头 `ef74d841`）以合并提交 `2871afcf` 并入，同步上游 release `v0.9.7`；随后 PR #46（`4cd0af83`，合并提交 `658aa879`）只改了 `CHANGELOG.md` 与 `changelog.json`（补上 SeasonCat 在 v0.9.7 的改动条目） |
| 祖先关系 | `d488ab61` 是 `658aa879` 的祖先；SeasonCat 领先 70 个提交（`ef74d841` 时为 67，加上 #45、#46 的合并提交与 `4cd0af83`），落后 0 个 |
| 子模块 | `concord` = `75f4014f`、`plugins/prism_ui` = `c661c804`，**两边完全一致**；`.gitmodules` 一致 |

### 文件计数

| 口径 | 文件数 | 行数 | 构成 |
|---|---|---|---|
| 原始 `git diff d488ab61 658aa879` | **1105** | +7980 / −12054 | 9 A、13 D、1019 M、64 R（R 全是 `com/follow/clash/**` → `com/season/cat/**` 以及 `.agents/skills/run-flclash`、`.claude/skills/run-flclash` 改名） |
| 去掉机械改名后（`xform(v0.9.7)` vs SeasonCat） | **202** | +2643 / −6717 | 9 A、13 D、180 M（比 `ef74d841` 多出的 2 个就是 PR #46 改的 `CHANGELOG.md`、`changelog.json`） |
| 其中：二进制（图标、头像、位图） | 49 | — | 几乎全是品牌图标 |
| 其中：生成文件（`lib/l10n/*`、`lib/models/generated/*`）+ `arb/*` | 17 | — | 删除免责声明、液态玻璃、贡献者区等字符串后重新生成 |
| 其中：**纯格式重排**（去掉空白与收尾逗号后完全相同） | 13 | — | 改名使行变长后由 `dart format` / `rustfmt` 重新折行，见 §3.14 |

即：真正需要人工关注的差异约 **120 个文本文件**（另加 changelog 两个文件），其余 900 多个文件都是改名噪声。

**复现命令**（在 `/workspace/work/linecat` 运行；`xform.py` 只往对象库写 blob/tree，不动任何 ref）：

```bash
T=$(python3 /workspace/work/sync-pre2/xform.py d488ab61)   # 本次得到 b891d267…
git diff --stat -M "$T" origin/main                        # 658aa879 时为 202 files
```

---

## 2. 机械性改名规则

### 2.1 自动规则（`/workspace/work/sync-pre2/rename.py` 中的 `R`，按顺序执行）

同一张表既作用于**文件内容**，也作用于**路径**（`xform.py` 对每个路径执行 `rn(path)`）。

| # | 正则（Python `re`） | 替换为 | 典型命中位置 |
|---|---|---|---|
| 1 | `github\.com/(concord-net\|chen08209)/FlClash(?![-\w])` | `github.com/koko123as/LineCat` | README、release_template、issue 模板、site、windows make_config `publisher_url` |
| 2 | `(concord-net\|chen08209)\.github\.io/FlClash(?![-\w])` | `koko123as.github.io/LineCat` | site、README |
| 3 | `chen08209\.github\.io/FlClash-fdroid-repo` | `koko123as.github.io/SeasonCat-fdroid-repo` | README、`site/assets/app.js` |
| 4 | `com\.follow\.clash` | `com.season.cat` | Android 包名/namespace、Dart channel 前缀、桌面 bundle id、Homebrew cask、`.agents/*` |
| 5 | `com/follow/clash` | `com/season/cat` | Kotlin/Java 源码目录（64 个 R 中的 62 个） |
| 6 | `com_follow_clash` | `com_season_cat` | JNI/原生符号 |
| 7 | `fl_clash` | `season_cat` | Dart 包名 `package:season_cat/…`、`pubspec.yaml name`、macOS `season_cat.app` |
| 8 | `FL_CLASH` | `SEASON_CAT` | 环境变量/常量 |
| 9 | `FlClash` | `SeasonCat` | 产品名、类名（如 `FlClashApplication` → `SeasonCatApplication`、`FlClashHttpOverrides` → `SeasonCatHttpOverrides`）、产物名 `SeasonCat-<ver>-…` |
| 10 | `flClash` | `seasonCat` | 驼峰标识 |
| 11 | `FLCLASH` | `SEASONCAT` | 如 `SEASONCAT_ACCEPT_DISCLAIMER`（SeasonCat 已整体删除该功能） |
| 12 | `flclash` | `seasoncat` | 小写名：`seasoncat.pac`、`seasoncat.rb` cask、skill 目录 `run-seasoncat` |
| 13 | `Fl Clash` | `Season Cat` | 文案 |
| 14 | `Flclash` | `Seasoncat` | 文案 |

`xform.py` 的例外：`plugins/code_forge/LICENSE`、`assets/data/GEOSITE.dat` 不改；含 `\0` 的二进制和非 UTF-8 文件不改；symlink（mode `120000`）只改路径不改目标。

> 注意规则顺序：4 必须先于 7/9，否则 `com.follow.clash` 会被部分替换。

### 2.2 自动规则覆盖不到、需手工（或追加到 `rename.py`）的二次改写

以下差异在 xform 后依然存在，每次同步上游都会再出现，建议补进 `rename.py`（标 ★ 的可以直接写成正则）：

| ★ | 上游（xform 后的样子） | SeasonCat | 位置 |
|---|---|---|---|
| ★ | `concord-net/SeasonCat`（由裸 `concord-net/FlClash` 经规则 9 得到） | `koko123as/LineCat` | `lib/common/constant.dart` `repository`；`.github/workflows/build.yaml`（`version` job 的 `if: &release`）；`.github/workflows/pages.yaml`（`tag`、`deploy` 两处 `if`）；`.github/release_template.md`（shields 下载徽章）；`README*.md`（shields、star-history）；`.agents/skills/release/SKILL.md`（`gh api`/`gh release` 的 `-R`）；`tool/build_site.sh` `SITE_REPOSITORY` 默认值；`tool/publish.dart` `_defaultRepository` |
| ★ | `com.follow.seasonCat.RunnerTests`（由 `com.follow.flClash` 得到） | `com.season.cat.RunnerTests` | `macos/Runner.xcodeproj/project.pbxproj`（3 处） |
| ★ | 单独出现的 `com.follow`（公司名） | `com.season` | `windows/runner/Runner.rc` `CompanyName`/`LegalCopyright`；`macos/Runner/Configs/AppInfo.xcconfig` `PRODUCT_COPYRIGHT`；`windows/packaging/exe/inno_setup.iss` `RemoveUserData`（`{userappdata}\com.follow\clash` → `{userappdata}\com.season\cat` 等 4 行） |
|  | `"clash"`（Windows 产品目录名） | `"cat"` | `windows/runner/Runner.rc` 的 `InternalName`、`ProductName`；inno 的 `…\clash` 目录。约束：`CompanyName.ProductName` 必须等于 `packageName`（`com.season.cat`），`test/tool/app_identity_test.dart` 有断言，因为 path_provider 用这两段拼数据目录 |
|  | Android `applicationId = "com.season.cat"` | `applicationId = "season.us.ci.cat"` | **只**改 `android/app/build.gradle.kts`；`namespace` 和 Kotlin 包仍是 `com.season.cat`。随之：README/README_zh_CN/`site/assets/app.js` 中 Intent action 写成 `season.us.ci.cat.action.START/STOP/TOGGLE`；`.agents/commands.md` 中 Android debug 数据目录写 `season.us.ci.cat.dev`。原因：已安装版本只有同 id 才能原地升级（`app_identity_test` 的 reason） |
|  | `chen08209`（发版/打包身份） | `koko123as`，邮箱 `338228400+koko123as@users.noreply.github.com` | `build.yaml` Homebrew/F-Droid 两个 push step 的 `destination-github-username`、`user-name`、`user-email`；`linux/packaging/deb/make_config.yaml` `maintainer`；`linux/packaging/rpm/make_config.yaml` `packager*`；`windows/packaging/exe/make_config.yaml` `publisher`；`brew tap chen08209/tap` → `brew tap koko123as/tap`（README×2、`site/assets/app.js`） |
|  | **保留** `chen08209` 的地方 | — | `.gitmodules`（prism_ui）、`lib/views/about.dart` 的 prism_ui 链接、`plugins/code_forge/README.md`、`.agents/architecture.md`、README 中的 prism_ui/致谢、`site/index.html` 一处 —— 这些指向真实的第三方仓库，**不要改** |
|  | F-Droid 链接 `…/repo?fingerprint=789D6D…12FD` | `…/repo`（去掉 fingerprint 参数） | README×2、`site/assets/app.js`（原因：上游 fingerprint 是上游签名 key 的，**推测**） |
|  | Telegram（`t.me/FlClash`、`t.me/+G-veVtwBOl4wODc1`、徽章、页脚） | 删除 | 见 §3.10。注意 `lib/common/ip_quality.dart`、`lib/core/service_probe.dart`、`test/common/ip_quality_test.dart` 中的 `t.me` 是探测目标，**保留** |
|  | `.github/homebrew_cask_template.rb` `uninstall quit: "com.season.cat"` | 写成单元素数组 `[ "com.season.cat", ]` | 纯形式差异（**推测**：旧数据迁移提交 `21e2c087` 曾在数组里加过 `com.follow.clash`，`f868e737` 删除迁移时留下数组形式）。可接受上游写法，也可保持 |

### 2.3 改名的格式副作用

`FlClash`→`SeasonCat` 每次 +2 字符，会把一些行推过 80 列（Dart）/100 列（rustfmt），需要重新格式化。这类文件在 §3.14 列出；同步后必须跑 `dart format .` 和 `cargo fmt`（`plugins/native/rust`、`services/helper`）。

---

## 3. 功能 / UI 差异（按领域）

### 3.1 品牌与图标

**是什么**：整套图标换成 SeasonCat 猫（提交 `c066ca02`）；没有采用上游的珊瑚色新图标、矢量启动图、macOS 深色图标。

**文件**
- 生成器：上游 `tool/generate_app_icons.dart`（Dart，读 `app.svg` 的 `#base/#art/#body/#halo` 等层）**已删除**；SeasonCat 新增 `tool/generate_app_icons.py`（Python，依赖 Pillow/cairosvg/fontTools/brotli）。猫的路径在 `assets_source/images/icon/glyph.svg` 的 `#cat`，底板是脚本里的 `PLATE_BASE`、`PLATE_BLOBS`（5 个径向渐变），`CAT_SHARE`、`bold_for` 等常量。原图 `assets_source/images/icon/app_source.png`（新增）。
- `Makefile` `icons` 目标改为 `python3 tool/generate_app_icons.py`。
- `.agents/commands.md` 的 “App and tray icons” 一节整段改写为 Python 流程。
- 源 SVG：`assets_source/images/icon/{app,glyph,status_1,status_2,status_3}.svg`（`status_4` 不变）。
- 产物（全部二进制或生成）：`assets/images/icon.{png,ico}`、`windows/runner/resources/app_icon.ico`、`site/icon.png`、`assets/images/tray/{macos,unix,windows}/status_*`、`android/app/src/main/ic_launcher-playstore.png`、`android/app/src/main/res/mipmap-*/ic_launcher*.webp`、`mipmap-xhdpi/ic_banner.png`、`mipmap-television-*/ic_launcher.webp`、`drawable-xxxhdpi/ic_launcher_art.webp`（新增，替代 `ic_launcher_halo.webp`）、`drawable/ic_launcher_{foreground,foreground_tv,monochrome,plate}.xml`、`android/service/src/main/res/drawable/{ic,ic_service}.xml`、`macos/Runner/AppIcon.icon/Assets/{art,plate}.png` + `icon.json`（去掉 dark specialization，只用 `image-name`）。
- Android 删除：`drawable/ic_launcher_art.xml`、`ic_launcher_glyph.xml`、`ic_splash.xml`、`ic_splash_glyph.xml`、`drawable-xxxhdpi/ic_launcher_halo.webp`；macOS 删除 `art_dark.png`、`plate_dark.png`。
- 启动屏：`android/app/src/main/res/values-v27/styles.xml`、`values-night-v27/styles.xml` 的 `windowSplashScreenAnimatedIcon` 用 `@drawable/ic_launcher_foreground`（上游 `@drawable/ic_splash`）；夜间额外加 `windowSplashScreenIconBackgroundColor=@color/ic_launcher_background`（因为猫是黑色）。
- 颜色：`values/ic_launcher_background.xml` `#F5F3FC`（上游 `#FDFCFC`）；`values/colors.xml` `shortcut_background` `#6666FB`（上游 `#F44847`）。
- About 页 logo：`lib/views/about.dart` `_AboutHero` 直接画 96px 的 `icon.png`，去掉上游的底板 `DecoratedBox` 与 `_logoInset`（因为 SeasonCat 的 icon.png 自带底板）。
- 测试：`test/android_tv_launcher_icon_test.dart` 大改（删掉 halo/splash glyph/快捷方式颜色=默认主色 三个测试）；删除 `test/tool/app_icon_glyph_test.dart`、`test/tool/mac_app_icon_test.dart`（它们测的是上游 Dart 生成器与深色图标）。

**同步时注意**：**keep ours**。上游改图标/生成器/启动图的提交一律不接；若上游往 `generate_app_icons.dart` 加了新产物（新尺寸、新平台），需要在 `generate_app_icons.py` 里手工补。上游新增引用 `ic_splash`、`ic_launcher_glyph`、`art_dark.png` 的代码/测试要改掉或丢弃。

### 3.2 主题默认色

- App 内默认主色 **未改**：两边 `lib/common/constant.dart` 都是 `defaultPrimaryColor = 0xFFF44847`。
- 只有 Android 启动器快捷方式底色 `shortcut_background` 改为 `#6666FB`（与新图标匹配），因此上游测试 “launcher shortcuts sit on the default primary color”（断言 `shortcut_background == defaultPrimaryColor`）在 SeasonCat 中被删除。

**同步时注意**：上游若修改 `defaultPrimaryColor` 可以接受；但 `colors.xml` 保持 `#6666FB`，并且不要带回那个相等断言。

### 3.3 仪表盘状态卡：出口国旗 + 国家代码胶囊

**是什么**（提交 `6d74ecd5`、`8872878a`、`27e7d5fa`、`de5ce9c9`、`6953e9d1`、`28129e64`）：
- 国旗缩小：`lib/views/dashboard/widgets/status_metrics.dart` `statusMetricsOf` 中 `badgeSize` standard 48→30、compact 40→28、mobile 48→32；`heroTop` 10→14、8→12、12→20。
- 国旗铺满圆形，无底盘、无阴影：`lib/views/dashboard/widgets/current_outbound_exit.dart` 删除 `_MarkShadow`；`_CircleFlag.imageBuilder` 返回 `SizedBox.square(child: flag)`；`FlagGlobePainter(shadows: const [])`。上游的国旗翻转动画保留。
- 国旗下方新增国家代码胶囊 `_CountryCode`（`AwaitedFlag` → 骨架，`CountryFlag` → 大写代码胶囊，颜色 `DashboardColors.of(context).tone`，`UnknownFlag` → 空），高度 `_codeChipHeight(large)` = 24/20。
- 布局：`OutboundExitRow.build` 改为左侧 `Column`（国旗居中于地址行 + 代码胶囊），`crossAxisAlignment: start`；新增 `_addressLine(context, ip, badge) = max(ip 行高, badgeSize)`、`_chipText(large)`（large 用 `footnote`，否则 `caption1`）。
- `outboundExitHeight(...)` 新增必填参数 `badgeSize`，调用方 `lib/views/dashboard/widgets/run_status.dart` `RunTimeStatusContent` 传 `metrics.badgeSize`。
- `lib/views/dashboard/widgets/card.dart` `DashboardChip` 新增参数 `text`（默认 `AppTextStyle.caption1`），`_IpChips`/`_QualityChip` 都传 `_chipText(large)`。
- 结果：移动端状态卡高度 188→200（`test/views/dashboard/run_status_test.dart`）。
- 测试：新增 `test/views/dashboard/status_exit_row_test.dart`；`test/views/dashboard/current_outbound_test.dart` 新增 “names the country in a chip under its small flag”“leaves the code out until a country is known”，删除 “on glass …”。
- 格式坑：`Center(child: _CountryCode(...))` 必须拆成多行，否则 CI `dart format` 检查失败（见 `/workspace/work/linecat-sync-097.md`）。

**同步时注意**：`current_outbound_exit.dart` 是**高冲突文件**。原则：上游对 IP 文本、质量 chip、国旗动画/加载逻辑的改动接受（take theirs），但保持 ours 的：小国旗尺寸、无阴影、`_CountryCode`、`_addressLine` 布局、`badgeSize` 参数链路。上游若再动 `statusMetricsOf` 或 `outboundExitHeight`，要合并而不是覆盖，并重新校对 `run_status_test` 的卡片高度。

### 3.4 底部导航（Dock）

**是什么**（`a7638c46` 先换成固定底栏，后 `4de6946f` 恢复悬浮/固定选项，`f3e0a830` 换成平面 Dock）：
- 新增 `lib/widgets/plain_navigation_dock.dart`：`PlainNavigationDock`（尺寸/内边距与 prism_ui `NavigationDock` 一致，复用 `NavigationDock.heightOf/insetOf` 与 `NavigationDockDestination`）、`PlainDockBar`、`_PlainDockItem`。无阴影、无玻璃、无果冻/弹性、无拖选、无长按选择，各项等宽，只点击切换。由 `lib/widgets/widgets.dart` 导出。
- `lib/pages/home.dart` `_HomeShell`：`NavigationDock(` → `PlainNavigationDock(`，并去掉 `import 'package:prism_ui/prism_ui.dart'`。
- 主题页“悬浮 / 固定”底栏选项保留（`lib/views/theme.dart` `_NavigationBarItem`，配置 `AppSettingProps.floatingNavigationBar` 默认 `true`，与上游相同）。
- 测试：`test/widgets/navigation_dock_test.dart` 几乎重写（测平面 dock：高度/内边距、无阴影无玻璃、点击切换、按压无形变、拖动不选、长按等于点击）；上游该文件中的 `ElasticPress`/tonal button 测试被搬到新文件 `test/widgets/elastic_press_test.dart`；`test/pages/home_test.dart`、`test/pages/home_tools_test.dart` 中 `FloatingNavigationBar` → `PlainDockBar`、`NavigationDock` → `PlainNavigationDock`；`test/widgets/bar_item_presence_test.dart` 删掉两个 glass/lens 测试。

**同步时注意**：上游对 `NavigationDock`（prism_ui 内）的改进不会自动生效。若上游改了 `home.dart` 中 dock 的构造参数，要同步到 `PlainNavigationDock` 的构造函数。上游往 `navigation_dock_test.dart` 加的测试：与 lens/弹性/拖动相关的丢弃；与 `ElasticPress`/按钮相关的放到 `elastic_press_test.dart`。`home_test.dart` 每次都会冲突在 `FloatingNavigationBar` 字样上——统一替换为 `PlainDockBar`。

### 3.5 代理页 App Bar（⚡ + ⋮，「滚动到已选」置顶）

**是什么**（`b456c15e`、`ef74d841`）：上游 `2b751aaf` 在手机上把延迟测试改成下拉刷新、把“滚动到已选”放到搜索旁。SeasonCat 用户要求保留原样：
- `lib/views/proxies/proxies.dart` `_ProxiesViewState`：新增 `_locateItem()`（`PopupMenuItem`，`AppGlyphs.locate`，`scrollToSelected`）；`build` 中 `delay = _isTab ? _delayAction() : null`（所有屏幕宽度都显示 ⚡），`primaryAction: delay`、`searchActions: [?delay]`，删除 `iconActions` 中的 locate；`menuItems = [if (_isTab) _locateItem(), ..._buildMenuItems(context, style)]`，即 ⋮ 菜单第一项是“滚动到已选”，其后分隔线，再是样式等。
- 上游的**下拉刷新测延迟保留**（`SliverRefresh` 仍在窄屏出现）。
- 测试：`test/widgets/proxies_pull_test.dart` 期望 bar 按钮为 `['Search', 'Delay test', 'More']`，窄桌面窗口也保留 ⚡，菜单中有“Scroll to selected”；`test/widgets/uncovered_views_test.dart` 断言 `scrollToSelected` 在菜单第一个 `Divider` 之上、`style` 在其下。

**同步时注意**：combine。上游对 `_buildMenuItems`、`_delayAction`、下拉刷新的改进接受；但 `build()` 里的 actions 组装保持 ours。上游如果再调整 phone/desktop 的 action 分配，此处必冲突。

### 3.6 已移除的 UI：免责声明、液态玻璃、贡献者、Telegram、PRE 角标

**免责声明**（`5f43ba67`）
- 删除 `lib/views/disclaimer.dart`（上游 517 行）、`lib/views/views.dart` 的 export、`lib/views/tools.dart` 的 `_DisclaimerItem` 与 import。
- `lib/bootstrap.dart`：删除 `_handlerDisclaimer()`、`_isDisclaimerAcceptedByEnvironment`（`SEASONCAT_ACCEPT_DISCLAIMER`）、`requestDisclaimerConsent` 的调用与 import。
- `lib/common/constant.dart`：删除 `disclaimerVersion`。
- `lib/models/config.dart` `AppSettingProps`：删除 `acceptedDisclaimerVersion`（旧配置中的该键被忽略）。
- `arb/intl_*.arb`（7 种语言）删除 `disclaimer*` 全部键；`lib/l10n/*` 重新生成。
- README 两份删除 “Unattended desktop / 无人值守的桌面环境” 段；`.agents/architecture.md`、`.agents/rules.md` 删除相关描述。
- 测试：`test/common/dialog_test.dart` 删掉 8 个 disclaimer 测试；`test/models/config_test.dart`、`test/providers/action_test.dart` 去掉 `acceptedDisclaimerVersion`；`test/widgets/filled_prefix_icons_test.dart` Tools 页分组数 `[4,3,5,5,3]`→`[4,3,5,5]`。

**液态玻璃**（`a7638c46`）
- `lib/enum/enum.dart` 删除 `LiquidGlassMode`；`lib/models/config.dart` `ThemeProps` 删除 `liquidGlass` 字段与 `_readLiquidGlass`（旧配置中的 `liquidGlass` 被忽略）。
- `lib/database/migration.dart` `_keepGlassLook` 改为 no-op（保留函数以维持迁移步骤编号）。
- `lib/application.dart` 不再给 `PrismApp` 传 `liquidGlass`（prism_ui 的 `LiquidGlassScope` 因此恒为 off）。
- 去掉 glass 分支：`lib/ui/scaffold/scaffold.dart`、`lib/ui/scaffold/scaffold_search.dart`（`_BarSearch.glass` 字段删除）、`lib/pages/home.dart`（`_FadeTabPage` 不再包 `LiquidGlassHost`）、`lib/pages/scan.dart`（`_buildTopBar()` 无参数）、`lib/pages/scan_overlay.dart`、`lib/views/dashboard/widgets/status_badge.dart`（删 `_glassBackground`、`_GlassTween`）、`lib/views/theme.dart`（删 `_LiquidGlassItem`）、`lib/views/theme_color.dart`（删 `themeLiquidGlassProvider`）、`lib/views/theme_preview.dart`（`MiniScreen`/`_MiniScreenPainter` 删 `liquidGlass`、`_paintGlassBar`、`blur`）、`lib/ui/icons/app_glyphs.dart`（删 `AppGlyphs.liquidGlass`）。
- arb 删除 `liquidGlass`、`ultra`。`.agents/liquid-glass.md` 改为说明 SeasonCat 无该设置。
- 测试：删除各处 “on glass …” 测试（`live_status_test`、`network_takeover_test`、`outbound_mode_test`、`appbar_actions_test`、`sheet_search_test`、`theme_test` 的 `group('liquid glass')`、`bar_item_presence_test`、`current_outbound_test`、`glyph_painter_test` 的 `liquidGlass` 项）；`migration_test` 改为 “drops a removed liquid glass setting through every step”；`config_test` 改为 “ignores the removed liquid glass setting”。
- prism_ui 子模块内的 glass 实现**未动**（子模块一致）。

**贡献者区 / Telegram**（`4c08de47`、`274124db`、`2456bb3a`）
- `lib/views/about.dart`：删除 `Contributor` 类、`_contributors`、贡献者 section、Telegram 链接项。
- 删除 `assets/images/avatar/{arue,june2}.jpg`；`pubspec.yaml` 删除 `assets/images/avatar/`。
- arb 删除 `otherContributors`、`appIconDesign`。
- `uncovered_views_test` 断言 Telegram 不存在、About 页 `GlyphBadge` 6→5。

**PRE 角标**（`b79cdf8b`、`e8214614`）
- `lib/manager/app_manager.dart` `AppEnvManager`：新增 `@visibleForTesting static bool debugBuild = kDebugMode;`；`_bannerMessage` 只在 developer build 返回 `DEVELOPER`，或 `debugBuild && globalState.isPre` 时返回 `DEBUG`；正式预发布不再显示角标。
- `test/lint/visible_for_testing.txt` 新增 `lib/manager/app_manager.dart AppEnvManager.debugBuild`；新增测试于 `test/manager/app_env_manager_test.dart`。

**同步时注意**：**keep ours（保持删除）**。上游新代码凡是引用 `LiquidGlassScope.of`、`TonalButtonTheme(glass:)`、`LiquidGlassStyle`、`themeLiquidGlassProvider`、`liquidGlass:`（MiniScreen/ThemeProps）、`disclaimer*`、`acceptedDisclaimerVersion`、`requestDisclaimerConsent`、`Contributor` 的，都要剥掉 glass/免责分支，只保留非 glass 路径。arb 中上游新加的 disclaimer/glass 字符串不要带回。上游给 `_bannerMessage` 的改动需要与 `debugBuild` 逻辑合并。

### 3.7 Android 原生

- 快捷设置磁贴实时同步（`df0198db`）：`android/app/src/main/kotlin/com/season/cat/TileService.kt` 新增 `companion object { fun syncWithRunState(context) }`，收集 `ServiceState.runState` 并调用 `requestListeningState`（异常记录日志）；`SeasonCatApplication.onCreate()` 中调用 `TileService.syncWithRunState(this)`。
- `CoreClient` watch 超时时序修复（`d05a5a93`）：`android/core/src/main/java/com/season/cat/core/CoreClient.kt` 中超时分支由 `lose()` 改为 `val first = !closed.getAndSet(true)`，先从 session 删除 watch，再 `if (first) onLost()`。
- applicationId（见 §2.2）。

**同步时注意**：combine。若上游改了 `TileService.kt` / `CoreClient.kt`，保留这两处补丁；若上游自己修了同样问题，可改用上游实现（**推测**这两处可考虑回馈上游）。

### 3.8 原生插件（Rust）与 Helper

- `plugins/native/rust/src/**`、`services/helper/src/**`：**无功能改动**，只有改名后 `rustfmt` 重新折行（见 §3.14）。
- `test/core/desktop/ipc_native_test.dart`：`_Frames` 新增 `_advance()`，把 `SocketException`（对端带未读帧被 reset）当作关闭（`265990ed`、`6f71aa37`、`a8788582`）。这是测试稳定性修复，非产品代码。

**同步时注意**：take theirs，然后 `cargo fmt`；`ipc_native_test.dart` 的 `_advance` 保留（combine）。

### 3.9 MASQUE / concord 内核与子模块

- 本次对比中 **`concord`、`plugins/prism_ui` 子模块 SHA 与上游完全一致**，无 MASQUE 差异进入 SeasonCat 主线。
- `/workspace/work/masque-handshake-only.md` 描述的 MASQUE `handshake-only` 是在内核仓库（concord-kite）的进行中工作，不在 `sync/flclash-v0.9.7` 中（另见 worktree `/workspace/work/lc-ui`，分支 `feat/masque-handshake-only`）。
- 另有 `origin/slint-ui` 分支（Slint/Rust UI 重写，见 `/workspace/work/linecat-audit.md`），不在本次对比范围。

**同步时注意**：子模块直接跟上游指针（take theirs）。若将来 SeasonCat 要用自带 MASQUE 改动的内核，需要把 `concord` 子模块指向 fork，并在本文补一节。

### 3.10 CI / 发版工作流、Homebrew、F-Droid、Telegram

- `.github/workflows/build.yaml`：
  - `version` job 的 `if: &release github.repository == 'koko123as/LineCat' && …`（只在本仓库 tag push 时发版）。
  - `Release` step 加 `id: release`；`Delete superseded prereleases` step 加 `if: ${{ !cancelled() && steps.release.outcome == 'success' }}`（`5ccb4de1`：Telegram 失败也清理旧预发布）。
  - Homebrew cask 推到 `koko123as/homebrew-tap`，F-Droid 推到 `koko123as/SeasonCat-fdroid-repo`，提交者身份 koko123as（`0c2e099b`）。
  - Telegram 推送 step 仍在，但因无 secret 每次失败（发版和清理仍成功）。
- `.github/workflows/pages.yaml`：两处 `github.repository == 'koko123as/LineCat'`。
- 新增 `.github/workflows/screenshots.yaml`（任意分支 push 且改了 `screenshot_test/**` 或该 workflow 时运行，或手动触发；Flutter `3.50.2`；渲染 `screenshot_test/ui_screenshots_test.dart`，产物在 `screenshot_test/goldens/`，已加入 `.gitignore`）。
- `.github/ISSUE_TEMPLATE/config.yml` 删除 Telegram 联系入口；`bug_report.yml` 去掉 “请到 Telegram 群交流”。
- `.github/release_template.md`、`.github/homebrew_cask_template.rb`：见 §2.2。
- 网站：`site/index.html` 页脚删 Telegram 链接；`site/assets/shared.js` 删 `footTelegram`（en/zh）；`site/assets/app.js` F-Droid 链接、Intent action、brew tap（见 §2.2）。
- changelog 工具（`05c02afa`）：`tool/src/changelog/git.dart` 新增 `_releaseSubject`、`VersionTag.ref` / `at()`、`Git.releaseCommits()`、`Git.resolveVersion()`，`versionTags()` 用 `chore(release): vX.Y.Z` 提交补上镜像缺失的 tag；`tool/src/changelog/builder.dart` 新增 `ChangelogBuildResult.underivable`、缺 boundary tag 时不推导该版本；`tool/src/changelog/verify.dart` 用 `resolveVersion` 判断 pending 并跳过 `underivable`；`tool/changelog.dart` 跳过提示文案。测试 `test/tool/changelog_verify_test.dart` 新增 2 个。原因：origin 没有上游的稳定 tag（如 `v0.9.6`），verify 会跳过对应条目。

**同步时注意**：workflow 文件 combine——接受上游的 job/step 变更，再重新套上仓库判断、`id: release` + 清理条件、koko123as 身份。changelog 工具若上游改动，必须保留 release-commit 回退逻辑，否则 CI `changelog verify` 会在镜像仓库失败。

### 3.11 文档

- `README.md`、`README_zh_CN.md`：shields/star-history 指向 koko123as/LineCat，删 Telegram 徽章与“支持”段中的 Telegram，删无人值守免责声明段，F-Droid 链接、brew tap、Intent action（§2.2）。
- `.agents/commands.md`（图标流程 + debug 包名）、`.agents/architecture.md`、`.agents/rules.md`、`.agents/liquid-glass.md`、`.agents/skills/release/SKILL.md`（`-R koko123as/LineCat`）。
- `SEASONCAT_VS_FLCLASH.md`（即本文件）：原为面向用户/维护者的简短改动摘要（基点写的是 `v0.9.7-pre.2`），v0.9.7 同步后改写为本差异地图，文件名不变。
- `CHANGELOG.md`、`changelog.json`：PR #46 在 v0.9.7 条目中补充了 SeasonCat 自己的改动（状态卡国旗、猫图标、About 页删减、代理页 App Bar、快捷设置磁贴、core watch 超时修复等）。

**同步时注意**：文档 combine；上游新增段落里如提到 Telegram、免责声明、液态玻璃、`chen08209/tap`、带 fingerprint 的 F-Droid 链接，按 §2.2 处理。

### 3.12 测试与长度棘轮（length ratchets）

- `test/lint/length_ratchets.txt`：SeasonCat 的值随文件变化调整。与上游的差异：
  - 删除条目：`file-exempt lib/models/config.dart`、`file-lines lib/views/theme_preview.dart 887`、`test/common/dialog_test.dart 650`、`test/widgets/navigation_dock_test.dart 1444`（文件已缩到默认上限以下）。
  - 收紧：`migration_test 725→722`、`config_test 1786→1784`、`home_test 2863→2860`、`action_test 1406→1400`、`live_status_test 2219→2091`、`theme_test 740→715`、`appbar_actions_test 638→605`、`bar_item_presence_test 1172→1093`。
  - 放宽：`current_outbound_test 1561→1594`、`uncovered_views_test 1132→1134`。
  - 规则：默认上限 lib/android `.kt` 800 行、test 600 行；只能收紧不能放宽多余的空间（`TIGHTEN`/`REMOVE`/`GONE`/`EXEMPT-STALE` 都会被检查）。
- `test/lint/visible_for_testing.txt`：新增 `AppEnvManager.debugBuild`。
- 新增测试：`test/views/dashboard/status_exit_row_test.dart`、`test/widgets/elastic_press_test.dart`、`screenshot_test/ui_screenshots_test.dart`。
- 删除测试：`test/tool/app_icon_glyph_test.dart`、`test/tool/mac_app_icon_test.dart`。
- `test/tool/app_identity_test.dart`：Windows `CompanyName`/`ProductName`/`InternalName` 断言改为 `com.season`/`cat`，Android 断言 `namespace = packageName` + `applicationId = "season.us.ci.cat"`。

**同步时注意**：棘轮文件**每次必冲突**。不要手工猜数字：合并后在仓库根目录跑 `/workspace/work/sync-pre2/ratchet.py`（脚本不在仓库里；其第 2 行把 `root` 硬编码为 `/workspace/work/wt-sync-pre2`、`prism` 硬编码为 `/workspace/work/sync-pre2/prism`（prism_ui 的单独检出），并 `os.chdir(root)`。使用前把 `root` 改成本次同步的 worktree，把 `prism` 改成与该 worktree 子模块指针一致的 prism_ui 检出（例如已初始化的 `<worktree>/plugins/prism_ui`），否则统计的是旧 worktree 的行数），按 OVER/TIGHTEN/REMOVE/GONE 输出修正。

### 3.13 配置与迁移兼容性

- `lib/models/generated/config.freezed.dart`、`config.g.dart` 随 `config.dart` 删除字段重新生成；同步后需跑 `dart run build_runner build`。
- 旧配置中的 `liquidGlass`、`acceptedDisclaimerVersion`/`disclaimerAccepted` 都被静默忽略（`config_test` 有覆盖）。
- 不迁移旧 FlClash（`com.follow.clash`）数据：迁移曾在 `21e2c087` 加入，后由 `f868e737` 整体删除，代码中已无 `com.follow`。

### 3.14 纯格式差异（13 个文件，去掉空白/收尾逗号后与上游一致）

`lib/main.dart`、`plugins/native/rust/src/proxy/{linux,pac,wininet}.rs`、`plugins/native/rust/src/window/windows/{instance,mod}.rs`、`services/helper/src/service/{core,protocol}.rs`、`test/common/app_update_test.dart`、`test/common/system_test.dart`、`test/database/read_apart_test.dart`、`test/pages/error_test.dart`、`test/tool/release_contract_test.dart`。另 `plugins/native/rust/src/launch/linux.rs` 也只是 rustfmt 把闭包改成块（加了花括号，所以未被上述判定捕获）。

**同步时注意**：take theirs 后重新格式化即可，不必手工合并。

---

## 4. 已删除的上游文件 / 功能

| 路径 | 说明 |
|---|---|
| `lib/views/disclaimer.dart` | 免责声明页与同意流程 |
| `tool/generate_app_icons.dart` | 上游 Dart 图标生成器（由 Python 版替代） |
| `test/tool/app_icon_glyph_test.dart` | 上游生成器测试 |
| `test/tool/mac_app_icon_test.dart` | 上游 macOS 深色图标测试 |
| `assets/images/avatar/arue.jpg`、`assets/images/avatar/june2.jpg` | 贡献者头像 |
| `android/app/src/main/res/drawable/ic_launcher_art.xml` | 上游 layer-list（halo+glyph），改为 webp |
| `android/app/src/main/res/drawable/ic_launcher_glyph.xml` | 上游矢量 glyph |
| `android/app/src/main/res/drawable/ic_splash.xml`、`ic_splash_glyph.xml` | 上游矢量启动图 |
| `android/app/src/main/res/drawable-xxxhdpi/ic_launcher_halo.webp` | 上游 halo 位图 |
| `macos/Runner/AppIcon.icon/Assets/art_dark.png`、`plate_dark.png` | 上游 macOS 深色图标层 |
| 功能（无独立文件） | `LiquidGlassMode` 与主题页液态玻璃选项；About 贡献者区与 Telegram；`SEASONCAT_ACCEPT_DISCLAIMER`；`disclaimerVersion`/`acceptedDisclaimerVersion`；预发布 PRE 角标；`AppGlyphs.liquidGlass`；arb 中 disclaimer*/liquidGlass/ultra/otherContributors/appIconDesign；GitHub issue 模板 Telegram 入口；网站 Telegram 页脚 |

## 5. SeasonCat 新增文件

| 路径 | 用途 |
|---|---|
| `lib/widgets/plain_navigation_dock.dart` | 平面悬浮底栏 `PlainNavigationDock`/`PlainDockBar`（无阴影、无弹性、只点击） |
| `tool/generate_app_icons.py` | 生成全部 App/启动器/通知/托盘图标（Python） |
| `assets_source/images/icon/app_source.png` | 猫图标原始美术稿 |
| `android/app/src/main/res/drawable-xxxhdpi/ic_launcher_art.webp` | 自适应图标前景层位图 |
| `.github/workflows/screenshots.yaml` | 自动渲染关键界面截图用于自查 |
| `screenshot_test/ui_screenshots_test.dart` | 截图用的 widget 测试（悬浮/固定底栏首页、主题页、状态卡国旗+代码、预发布无角标） |
| `test/views/dashboard/status_exit_row_test.dart` | 出口行：代码胶囊字号、国旗居中、检测环不越界 |
| `test/widgets/elastic_press_test.dart` | 从上游 `navigation_dock_test.dart` 搬出的 `ElasticPress`/tonal 按钮测试 |
| `SEASONCAT_VS_FLCLASH.md` | 本差异地图（原为简短改动摘要） |

---

## 6. 上游同步流程 checklist

前置：在 `/workspace/work/linecat` 中 `git fetch origin --tags && git fetch up --tags`；为同步单独建 worktree 与分支（命名惯例 `sync/flclash-vX.Y.Z[-pre.N]`），不要在别人正在发版的 worktree 里操作。

1. **确定三个点**：`OURS=origin/main`；`THEIRS=<上游新 tag>`；`BASE=<上一次同步的上游 tag>`（本次之后为 `v0.9.7` = `d488ab61`；可用 `git merge-base origin/main <新tag>` 校验）。
2. **虚拟改名感知合并**（避免改名噪声冲突；历史数据：pre.2 同步原生 merge 144 冲突 → 虚拟 59；v0.9.7 同步 32 → 2）：
   - `TB=$(python3 /workspace/work/sync-pre2/xform.py $BASE)`；`TT=$(python3 /workspace/work/sync-pre2/xform.py $THEIRS)`；把 `TB`、`TT` 包成 commit（`git commit-tree`），记到类似 `/workspace/work/sync097-virt.txt` 的文件。
   - 以 `TB` 为 base、`OURS` 和 `TT` 为两侧做三方合并（`git merge-tree` 或在临时分支上 `git merge`），解决冲突。
   - 把结果树写进一个**真正的**合并提交：父提交为 `OURS` + `THEIRS`（真实上游 tag，而不是 xform commit），这样历史里 `git merge-base` 下次能正确找到上游基点。
   - 合并前先把 §2.2 的 ★ 规则补进 `rename.py`，能再减少冲突。
3. **复查新进入的上游文本**：`git grep -nE 'FlClash|flclash|fl_clash|com\.follow|concord-net/(FlClash|SeasonCat)|chen08209/tap|t\.me/FlClash|fingerprint=|LiquidGlass|liquidGlass|disclaimer|Disclaimer'`，逐条按 §2.2/§3.6 处理（保留 prism_ui/code_forge 的 chen08209、探测用的 t.me）。
4. **经常复发的冲突文件**（按经验优先看）：
   - `test/lint/length_ratchets.txt`（每次）
   - `lib/views/theme_preview.dart`、`lib/views/theme.dart`、`lib/views/theme_color.dart`（液态玻璃参数）
   - `lib/views/dashboard/widgets/current_outbound_exit.dart`、`status_metrics.dart`、`card.dart`、`run_status.dart`
   - `lib/views/proxies/proxies.dart`、`test/widgets/proxies_pull_test.dart`、`test/widgets/uncovered_views_test.dart`
   - `lib/pages/home.dart`、`test/pages/home_test.dart`、`test/widgets/navigation_dock_test.dart`
   - `lib/views/about.dart`、`lib/views/tools.dart`、`lib/bootstrap.dart`、`lib/models/config.dart`
   - `lib/manager/app_manager.dart`、`.github/workflows/build.yaml`、`tool/src/changelog/*`
   - 图标相关（上游改图标就会有大量二进制冲突 → 一律取 ours，再跑 `python3 tool/generate_app_icons.py` 看是否需要新产物）
   - `arb/intl_*.arb` + `lib/l10n/*`（取上游后删掉已移除功能的键，再 `flutter gen-l10n`）
5. **重新生成**：`flutter gen-l10n`；`dart run build_runner build --delete-conflicting-outputs`（`config.freezed.dart`/`config.g.dart`）。
6. **格式化**（CI 会严格检查）：`dart format .`；`cargo fmt`（`plugins/native/rust`、`services/helper`）。已知坑：
   - 改名使行变长 → 必须重新折行（§3.14）。
   - `Center(child: _CountryCode(...))` 这类嵌套必须拆行，否则 `dart format --output=none --set-exit-if-changed` 失败；排查时可在临时分支上让 CI 打印 `dart format --output=show` 的 diff（v0.9.7 同步时用过临时 probe 分支，用完已删）。
7. **静态检查与测试**：`flutter analyze`；`flutter test`；跑棘轮脚本（§3.12，先改脚本里的硬编码路径）；确认 `test/lint/visible_for_testing.txt`。
8. **changelog**：`dart run tool/changelog.dart verify`。origin 缺少上游稳定 tag 时会跳过对应版本（依赖 §3.10 的 release-commit 回退）；`changelog.json` 中上游已写好的版本条目直接接受。
9. **更新文档**：本文件 `SEASONCAT_VS_FLCLASH.md`（§1 基点 tag/commit、计数，§3 新增差异）；`CHANGELOG.md`/`changelog.json` 中补 SeasonCat 自己的条目（v0.9.7 时由单独的 PR #46 补）。
10. **PR 与合并**：PR 合入 `main`，合并方式 **merge**（不 squash、不 rebase），显式标题/说明；等待 CI 全绿。
11. **打 tag 发版**：
    - 在**合并后的 `main` HEAD** 上打**轻量 tag**：稳定版 `vX.Y.Z`，预发布 `vX.Y.Z-pre.N`（例：`v0.9.6-pre.5` 打在 `df0198db`，无单独 release commit）。
    - **不要**打 `-rs` 等其它后缀 tag。
    - 只在 `koko123as/LineCat` 上 tag push 会触发发版（`build.yaml` `version` job）。
    - 观察 Release workflow：Telegram step 会失败（无 secret），属预期；Release 与“Delete superseded prereleases”仍应成功。
    - 注意：SeasonCat 的预发布编号独立于上游。origin 上 `v0.9.7-pre.1` 指向 `60f211ce`，而上游的 `v0.9.7-pre.1` 指向另一个提交（`75e06dad`）；origin 的稳定版 `v0.9.7` 打在 `658aa879`（#46 合并后的 main），上游的 `v0.9.7` 则是 `d488ab61`；同名 tag 两边可能指向不同提交，所以本地 fetch 了 `up --tags` 后，打 tag 前一定要先 `git ls-remote origin 'refs/tags/v*'` 核对，推送时只推这一个 tag（`git push origin vX.Y.Z`），不要 `--tags`。

---

*生成方式*：`/workspace/work/linecat` 中 `xform.py d488ab61` → tree `b891d267`，先与 `ef74d841`（PR #45 头）做 `git diff -M` 写成 §2–§6；PR #45、#46 合并后对 `origin/main` = `658aa879` 重跑 §1 命令，§3 的功能差异不变，只多了 changelog 两个文件。更新时间 2026-12-21 CST。
