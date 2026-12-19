# SeasonCat 相对 FlClash 的改动

截至同步上游 `v0.9.7-pre.2` 后的 main（2026-12-20）。

## 基点

- 基于上游 [concord-net/FlClash](https://github.com/concord-net/FlClash)（原 chen08209/FlClash）预发布 `v0.9.7-pre.2`（`6f229a23`），以合并提交同步；上一基点为 `v0.9.6`（`dc3f6201`）。
- 领先上游 55 个提交（其中 5 个合并提交，含本次同步），落后 0 个。

## 品牌与包名

- 全面改名为 SeasonCat，Dart 包名 `fl_clash` → `season_cat`（`eb5e42ea`）。
- Android 包 `com.follow.clash` → `com.season.cat`（`d3763fe7`）；Dart 通道前缀、core bundle id（`4eb41ade`）和桌面端标识（`fb98e116`）同步修改。代码中已无 `com.follow.clash`。
- Android `applicationId` 为 `season.us.ci.cat`（`ab2a58a3`），`namespace` 与 Kotlin 包为 `com.season.cat`。
- 不迁移旧 FlClash 数据：迁移逻辑曾加入（`21e2c087`），后整体删除（`f868e737`）。
- 删除免责声明页（`5f43ba67`）；关于页去掉 Telegram 链接和贡献者头像区（`4c08de47`、`274124db`）。
- 新猫图标（`c066ca02`），同步时未采用上游的新珊瑚色图标、矢量启动图与 macOS 深色图标；安装包发布者、deb/rpm 维护者、版权改为 koko123as（`c6b36858`）；网站与 README 链接指向 koko123as（`b1b104e4`、`2456bb3a`）。

## 界面

- 移除液态玻璃设置及 `LiquidGlassMode`，旧配置中的 `liquidGlass` 读取时忽略（`a7638c46`）。
- 主题页保留"悬浮 / 固定"底栏选项（`4de6946f`）。
- 悬浮底栏换成自写的平面版 `PlainNavigationDock`（`f3e0a830`）：尺寸与原版一致，无阴影、无果冻/弹性动画、无长按拖选，只能点击切换，各按钮等宽。
- 状态卡圆形国旗铺满整圆、无底盘和阴影（`6d74ecd5`），下方加国家代码胶囊（`8872878a`）；上游新增的国旗翻转动画保留，但不带阴影。
- 预发布版不再显示 PRE 角标（`b79cdf8b`、`e8214614`）；上游把 SAFE MODE 改名为 Developer 版，其 DEVELOPER 角标与本地调试的 DEBUG 角标保留。

- 同步上游 `v0.9.7-pre.2` 时，上游新代码里的液态玻璃（状态徽章玻璃背景、开关透镜测试）和免责声明相关测试都未带回。

## Android

- 快捷设置磁贴随应用内启停实时同步，无需下拉刷新（`df0198db`）。
- 修复 `CoreClient` watch 超时时序：先退出会话再报告 lost（`d05a5a93`）。

## 内核

- concord / native 插件无功能改动，仅有改名带来的格式调整（`4151756e`、`2ff4bcea`）。

## CI 与发版

- 发版 job 只在 `koko123as/LineCat` 的 tag 推送时触发；Homebrew cask 为 `seasoncat.rb`（推到 `koko123as/homebrew-tap`），F-Droid 推到 `koko123as/SeasonCat-fdroid-repo`（`0c2e099b`）。
- 产物命名 `SeasonCat-<版本>-<平台>...`，预发布使用 `vX.Y.Z-pre.N` tag。
- Telegram 推送失败时仍清理被取代的旧预发布（`5ccb4de1`）。
- changelog 按 `chore(release): vX.Y.Z` 提交定位版本范围（`05c02afa`）。
- 新增 `screenshots` 工作流，自动生成 UI 截图用于自查（`f3c682b5`、`ce201729`、`7852c2a0`、`0889cdb9`、`9464d26f`、`29a80494`）。

## 其他

- 改名后的重新格式化提交，以及文档、`.agents/*` 路径同步（`cfc22924`）。
