# PowerMonitor 开源发布与宣传指南

这是一份可以直接照着执行的 GitHub 发布与对外宣传素材包。包含仓库介绍、Topics、Release 文案、分平台帖子草稿、演示动线、发布清单以及必须在宣传中避免的夸大表述。

> 仓库地址已指向 `https://github.com/JunGuZ/power-monitor`。如果你之后修改仓库名或账号，请同步替换文案中的地址；不要把方括号说明原样发到社区。

## 1. 一句话定位

**中文主标语：**

> 原生、轻量、本地优先的 Windows 功率监控——多显卡读数、SQLite 用电历史、拖拽放大曲线，无账号、无云端、无遥测。

**英文：**

> A native, lightweight, local-first Windows power monitor with multi-GPU readings, SQLite history, and Argus-style drag-to-zoom charts. No accounts, no cloud, no telemetry.

**短版本（适合社交平台）：**

> 一个约 2 MB、用 Rust + Win32 写的 Windows 功率监控，本地 SQLite 记录用电历史，还能拖拽放大历史曲线。

## 2. GitHub 仓库设置

### 2.1 建议仓库名

- 首选：`power-monitor`
- 备选：`PowerMonitor-Windows`、`power-monitor-win`

创建前先搜索 GitHub 是否有高度同名项目。如果有，请在 README 标题中保留 **PowerMonitor** 项目名，并通过 Topics 和描述区分（例如 `Windows native`、`Rust Win32`）。

### 2.2 About 描述

中文（放 GitHub About 或 README 摘要）：

```text
轻量原生 Windows 功率监控：多显卡读数、SQLite 本地历史、拖拽放大曲线、托盘常驻与开机自启。Rust + Win32，无账号、无云端、无遥测。
```

English:

```text
Lightweight native Windows power monitor with multi-GPU readings, local SQLite history, drag-to-zoom charts, tray & autostart. Rust + Win32, zero telemetry.
```

### 2.3 Topics 建议

```text
windows
rust
win32
power-monitor
battery-monitor
gpu-monitoring
sqlite
desktop-app
energy-monitoring
system-tray
autostart
privacy
no-telemetry
native-app
hardware-monitoring
```

建议选 12–16 个，不要超过 GitHub 限制，也不要塞入与内容无关的热门标签。

### 2.4 社交预览图

在仓库 `Settings → General → Social preview` 上传：

```text
docs/assets/social-preview.png
```

尺寸为 `1280×640`，文件约 150 KB。

### 2.5 其他建议设置

- 确认 `LICENSE` 在仓库首页被识别为 MIT。
- 打开 Issues；如需讨论区可开启 Discussions。
- 在 `Security` 中开启 **Private vulnerability reporting**（如可用）。
- 首个 Release 发布后，将仓库简介的链接或 README 下载入口指过去。
- 不要提交 `target/`、本地数据库、历史版本 exe 与临时截图（`.gitignore` 已处理常见项）。

## 3. 功能卖点排序

宣传时建议按“对用户的价值 → 技术特点”排序：

1. **原生轻量**：约 2 MB 单文件 exe，无 Electron / WebView2 / 运行时。
2. **隐私与本地优先**：不联网、不登录、无遥测，数据只在 `%LOCALAPPDATA%\PowerMonitor`。
3. **像 Argus 一样看历史**：拖拽选区、逐级放大到 10 分钟、悬停读数、重置视图。
4. **多显卡识别**：DXGI 枚举硬件适配器，PDH 汇总 GPU 负载，NVIDIA 通过 NVML 读取功耗/温度。
5. **诚实的功率口径**：电池放电用实测，插电/台式机明确标注估算；没有的读数显示 `—`。
6. **SQLite 历史**：分钟级每日统计 + 10 秒级持久明细。
7. **桌面细节**：托盘常驻、开机自启、启动隐藏、关闭到托盘、自定义图标、高 DPI 适配。

## 4. GitHub Release 文案（v3.3.0）

标题：

```text
v3.3.0 — Argus-style drag-to-zoom history, 10s detail archive & native dashboard
```

正文可直接复制 `docs/releases/v3.3.0.md`，并上传：

- `PowerMonitor-v3.3.0.exe`
- 校验值：`60582adf0e9a56717f278541b48427998c2f5b4fd2a19cd460b51a9f5a43752a`
- 文件大小：`2,125,312` bytes

发布前重新确认最终 exe 的 SHA-256（重新构建会变化）。

Release 附件命名保持稳定：

```text
PowerMonitor-v3.3.0.exe
```

## 5. 截图与视觉素材

仓库内已准备：

| 文件 | 用途 |
| --- | --- |
| `docs/assets/social-preview.png` | GitHub 社交预览、文章封面 |
| `docs/assets/app-icon.png` | 图标素材 |
| `docs/assets/live-dashboard.png` | 实时总览截图 |
| `docs/assets/history-selection.png` | 拖拽选区 + 浮出「放大到所选」 |
| `docs/assets/history-zoom10.png` | 放大到 10 分钟的高分辨率曲线 |
| `docs/assets/history-hover.png` | 悬停参考线和读数气泡 |
| `docs/assets/settings.png` | 设置页与滑动开关 |
| `docs/assets/history-compact.png` | 最小窗口布局（可选） |

> 截图使用演示数据。发布文章时请注明“截图使用演示数据，实际读数取决于硬件与驱动”。

### 5.1 推荐录制一段演示 GIF

工具建议：ScreenToGif（Windows，开源免费），参数建议 12–15 fps、宽 900–1100 px、控制在 5–8 MB 内。动线：

1. 打开实时总览，停留 2 秒（展示实时数据、显卡、曲线）。
2. 切到「用电历史」，点击某一天进入详情。
3. 在曲线上拖动选择区间，浮出「放大到所选」。
4. 点击放大，再拖选一次放大到 10 分钟。
5. 悬停在尖峰上显示时间与功率提示。
6. 点击「重置视图」。
7. 切到「设置」，拨动一个开关再拨回。
8. 展示托盘右键菜单。

文件名建议：`docs/assets/demo.gif`，并在 README 预览区放在首屏。

## 6. 技术文章草稿（掘金 / 博客园 / 个人博客）

### 标题候选

- 《2 MB 的 Windows 功率监控：用 Rust + 原生 Win32 写一个本地优先的 Argus 式历史曲线工具》
- 《我为什么不用 Electron 写系统工具：Rust + Win32 打造 PowerMonitor》
- 《从电池读数到 10 分钟历史曲线：PowerMonitor 开源了》

### 文章结构

1. **起因**：现有功耗工具要么重、要么联网、要么把估算写成实测。想做一个小、透明、数据留在本地的工具。
2. **成品展示**：实时总览、历史拖拽放大、悬停读数、设置开关（配图/GIF）。
3. **硬件数据怎么读**：
   - `GetSystemTimes` 获取 CPU 使用率；
   - 电池放电功率来自 Windows 电池状态，并解释为什么插电只能估算；
   - DXGI 枚举硬件适配器，PDH GPU Engine 计算负载；
   - NVIDIA NVML + LUID/UUID 映射读取多卡功耗和温度；
   - 读不到就返回 `—`，不伪造 0。
4. **SQLite 数据模型**：
   - `minute_samples`、`detail_samples`、`trend_samples`、`legacy_daily`、`settings`；
   - 跨午夜拆账、休眠时间拒绝补算；
   - 10 秒明细持久化，旧数据分钟回退。
5. **Argus 式选区交互实现**：
   - 鼠标捕获 + 像素到分钟映射；
   - 选区最小 10 分钟归一化；
   - 最小窗口 10 分钟封顶；
   - GDI+ 抗锯齿平滑曲线 + 渐变填充 + 悬停气泡。
6. **踩坑**：
   - “Windows 上整机功率 API 不存在”的口径问题；
   - 虚拟显示适配器混入（需用 D3DKMT 适配器类型过滤）；
   - DPI、自绘按钮与焦点；
   - 无签名程序的 SmartScreen 提示。
7. **边界与后续计划**：只统计运行时、无进程归因、CPU 温度未实现、非电表级精度。
8. **结尾**：贴 GitHub 地址、Release、欢迎反馈硬件兼容性。

### 开头文案示例

> 我一直想要一个足够轻的 Windows 功耗监控：打开就能看到当前整机功率、显卡负载和今天的用电，能翻历史，最好还能像 Argus 那样在曲线上拖一段放大看看。
>
> 市面上的选择要么功能太重，要么要联网、登录，或者干脆把估算的功耗画成“实测”。于是我写了 PowerMonitor：Rust + Win32，单个约 2 MB 的 exe，本地 SQLite，不联网、不登录、无遥测。
>
> 这篇不吹“精准计量”——电池放电时用 Windows 的电池读数，插电/台式机明确标估算；驱动不给的显卡功耗显示 `—`。下面分享它怎么采集、怎么存、以及历史曲线交互是怎么画出来的。

## 7. V2EX 分享文案

标题：

```text
[分享创造] 写了一个 2MB 的原生 Windows 功率监控，支持多显卡、SQLite 历史和拖拽放大曲线
```

正文：

```text
最近想在自己的 Windows 笔记本上看功耗和用电趋势，试了几个工具要么太笨重，要么要联网/登录，索性用 Rust + 原生 Win32 写了一个小工具，现在开源了。

PowerMonitor 目前的功能：
- 实时总览：整机功率、今日用电、CPU 使用率、每块显卡的负载/温度/可读的功率
- 多显卡：DXGI 枚举硬件适配器，排除虚拟显示；NVIDIA 的功耗温度走 NVML，其他显卡驱动不给的读数显示 —
- 本地 SQLite：按分钟算每日用电，新增了 10 秒粒度的明细历史
- 历史交互：点日期进入当天，在曲线上拖一段范围，点“放大到所选”逐级放大，最小到 10 分钟；悬停有时间和功率
- 托盘 + 开机自启 + 关闭到托盘（当前用户 HKCU Run，不需要管理员）
- 不联网、无遥测、无账号

需要先说清楚的限制：
- 电池放电时用的是 Windows 报告的电池放电功率；插电或台式机是模型估算，界面会明确标“估算”，不能当墙插电表用
- 目前只在 Windows 11 + AMD 核显笔记本上实际验证，Intel/NVIDIA/独显机型的兼容性欢迎反馈
- CPU 温度还没做；只统计程序运行期间
- exe 没做代码签名，SmartScreen 可能提示未知发布者

界面截图和源码：
https://github.com/JunGuZ/power-monitor

欢迎提硬件反馈和拍砖。
```

## 8. 知乎 / 少数派 / 今日头条 面向普通用户的文案

### 标题候选

- 《不想装全家桶，我自己写了一个 2MB 的 Windows 功耗监控》
- 《Windows 上看用电和功耗，我做了一个不联网的小工具》
- 《一个开源 Windows 功耗监控的取舍：哪些是实测，哪些只能估算》

### 正文框架

```text
我平时用笔记本，想知道两件事：现在整机大概多少瓦、今天累计用了多少度电。

后来发现不少工具把“估算”直接写成“实测”，或者需要联网/登录，体量也比较大，于是自己用 Rust 和原生 Win32 写了一个，叫 PowerMonitor，现在开源了。

它主要做这些事：
1. 实时看整机功率、CPU 使用率、显卡负载和可读的温度/功率；
2. 每天自动结算用电，保存在本机 SQLite；
3. 历史曲线可以像 Argus 那样拖一段放大，最小看 10 分钟，悬停能看具体时刻的读数；
4. 托盘常驻，可以设置开机自启、启动隐藏。

我觉得它比较有价值的地方是“诚实”：电池放电时才用电池的真实读数，插电和台式机是明确标注的估算；驱动没有的显卡功耗就显示 —，不硬凑一个数。数据全部在 %LOCALAPPDATA%\PowerMonitor，不联网也不上传。

目前还是早期版本，CPU 温度和更多显卡的功耗支持还没做，也只在 AMD 核显的 Windows 11 笔记本上做了主要验证。欢迎试用并反馈。

项目地址：https://github.com/JunGuZ/power-monitor
```

## 9. 短内容平台（小红书 / 即刻 / 微博 / B站动态）

```text
给 Windows 写了个超小的功耗监控 PowerMonitor
2MB 左右，Rust + 原生 Win32，不弹窗、不联网、不登录。

能看到：
- 整机功率 / 今日用电 / CPU 使用率
- 每块显卡的负载、温度、能读到的功耗
- 本地 SQLite 用电历史
- 拖拽选区放大历史曲线，最小到 10 分钟
- 托盘常驻 + 开机自启

不吹评测级精度：电池放电用系统读数，插电会明确写“估算”，读不到的就显示 —。
开源地址在评论区 / 主页，欢迎测试反馈
```

（若平台不适合 emoji，请删掉表情。）

## 10. 海外平台草稿

### X / Twitter thread

```text
I built PowerMonitor — a native Windows power monitor in Rust that stays tiny (~2 MB), local-only, and honest about what it can actually measure.

• Multi-GPU readings (DXGI + PDH + NVML)
• Local SQLite history
• Argus-style drag-to-zoom charts down to 10 minutes
• Tray, autostart, no admin
• No accounts, no cloud, no telemetry

Battery discharge uses Windows' reported rate. AC/desktop totals are clearly labeled estimates; unavailable GPU telemetry shows "—" instead of a fake 0.

Screenshots use demo data. Code + release: https://github.com/JunGuZ/power-monitor

Feedback on Intel / NVIDIA / dual-GPU laptops is very welcome.
```

### Show HN

标题：

```text
Show HN: PowerMonitor – Native 2 MB Windows power monitor with local SQLite history
```

正文：

```text
I wanted a small, local-first Windows tool to see current power draw, per-adapter GPU load, and today's energy history. Most options were heavy, cloud-connected, or presented estimated AC power as if it were a measurement.

PowerMonitor is written in Rust using Win32 and GDI/GDI+ directly. It uses Windows battery discharge telemetry when on battery, DXGI + PDH for adapters and GPU engine utilization, and NVML/D3DKMT where available for GPU power/temperature. Missing telemetry is shown as "—".

History is stored in SQLite under %LOCALAPPDATA%, including minute aggregates and persistent 10-second detail samples. The history chart supports drag-selection zoom with a 10-minute minimum window and a hover readout.

Caveats: Windows 10/11 x64 only, unsigned release, CPU temperature not implemented yet, and only primarily tested on an AMD iGPU Windows 11 laptop. I'd appreciate feedback on other hardware.

https://github.com/JunGuZ/power-monitor
```

### Reddit（r/rust / r/windows 等）

发帖前先读每个 subreddit 关于 self-promotion 的规则。摘要：

```text
[Release] PowerMonitor v3.3.0 — a native Rust/Win32 Windows power monitor (~2 MB) with local SQLite history and drag-to-zoom charts

I've been building a small native Windows power monitor in Rust without Electron/WebView. It stores data locally in SQLite, enumerates hardware adapters via DXGI, reads GPU engine load through PDH, and uses NVML/D3DKMT where available.

The newest version adds an Argus-style brush selection on the history chart, repeated zoom with a 10-minute minimum window, hover readout, and persistent 10-second detail samples.

It does not fake readings: battery discharge uses Windows telemetry, AC/desktop totals are labeled estimates, and unsupported GPU telemetry shows "—". No network, telemetry, or accounts.

Still early: CPU temp is not implemented, release is unsigned, and testing so far is mainly on one AMD iGPU laptop. Happy to hear hardware feedback. MIT licensed.

Repo / release: https://github.com/JunGuZ/power-monitor
```

## 11. Product Hunt（可选）

- Name: `PowerMonitor`
- Tagline: `Tiny native Windows power monitor with local history and no telemetry`
- Description:

```text
PowerMonitor is a ~2 MB native Windows app for tracking current power draw, today's energy, CPU load, and GPU adapter readings. It stores minute and 10-second history locally in SQLite, lets you drag-select and zoom historical charts down to 10 minutes, and lives quietly in the tray with optional autostart. No account, no cloud, no telemetry.
```

- First comment: explain measurement honesty (battery measured, AC/desktop estimated), current Windows-only support, unsigned binary, invite Intel/NVIDIA/dual-GPU feedback.

## 12. 宣传口径红线（非常重要）

为了长期可信度，请不要使用以下表述：

| 不要说 | 建议改说 |
| --- | --- |
| “精准测量电脑真实功耗 / 和电表一样准” | “电池放电时使用系统电池读数；插电与台式机为明确标注的模型估算” |
| “支持所有显卡功耗监控” | “支持多显卡负载；GPU 功耗目前主要支持 NVIDIA NVML，其余驱动提供才显示” |
| “支持 CPU 温度监控” | “CPU 温度暂未实现” |
| “后台自动全天候记录” | “仅程序运行时采样，可开机自启并常驻托盘” |
| “实时监控每个软件/进程的耗电” | “系统级读数，不做进程功耗归因” |
| “轻量无依赖，Windows 绿色软件” | “单个 exe，无需安装运行时；SQLite 已打包进程序” |
| “绝对隐私安全” | “无网络、无遥测、无账号，数据仅保存在本地；发布包暂未签名” |
| “全平台” | “Windows 10 / 11 x64” |

另请注意：

- 截图使用演示数据时，在文章或图注中注明。
- 不要把不同机器的读数当作横向评测结论。
- 如果引用“内存占用 2.8 MB”这类任务管理器截图，请注明是特定版本、特定时刻的测量结果，不代表所有硬件/场景。

## 13. 发布前检查清单

### 仓库

- [ ] 更新仓库名为统一名称，确认 README 与宣传文案中的仓库地址正确
- [ ] 设置 About 描述与 Topics
- [ ] 上传 `docs/assets/social-preview.png` 作为社交预览
- [ ] 确认 `LICENSE`、`README.md`、`README.en.md`、`CHANGELOG.md` 位于根目录
- [ ] 开启 Issues 与 private vulnerability reporting
- [ ] 检查 `.gitignore` 生效：不提交 `target/`、本地 exe、数据库和临时 png
- [ ] 检查 README 图片相对路径可访问
- [ ] 核对 Copyright 持有人（当前为 `JunGuZ`）与许可证选择（当前为 MIT）

### Release

- [ ] 版本号 `Cargo.toml` 与 tag 一致（当前 `3.3.0`）
- [ ] 重新运行 `cargo test`
- [ ] 重新运行 `cargo build --release` 并确认图标正常
- [ ] 上传 `PowerMonitor-v3.3.0.exe`（已发布时在 Releases 中确认附件可下载）
- [ ] 重新计算 SHA-256 并写入 Release Notes
- [ ] Release 正文包含升级说明、限制和截图

### 宣传

- [ ] 文章/GIF 展示选区放大和悬停读数（这是当前最有记忆点的功能）
- [ ] 文案明确“估算 vs 实测”口径
- [ ] 请求 Intel / NVIDIA / 双显卡硬件反馈
- [ ] 先在一两个社区发布，收集首批反馈后再多平台转发，避免同质刷屏
- [ ] 给首批 Issue 及时回复并致谢

## 14. 首周运营建议

1. **第 1 天**：发布 GitHub Release；在掘金或个人博客发技术文章（含 GIF、架构和踩坑）。
2. **第 2 天**：V2EX 分享帖；到少数派 Matrix 或知乎专栏发产品向版本。
3. **第 3–5 天**：整理首个硬件兼容性反馈 Issue，修复明显问题后发 v3.3.x 补丁。
4. **第 1 周末**：录一条 30–45 秒的演示 GIF/短视频，二次传播；把用户反馈归类进 Roadmap。
5. 对所有“某显卡显示 — / 某机型读数异常”的反馈保持统一回复：先确认设备与驱动，说明数据来源，不为了好看伪造数值。
