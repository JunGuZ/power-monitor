<div align="center">
  <img src="docs/assets/app-icon.png" width="96" alt="PowerMonitor 图标" />
  <h1>PowerMonitor</h1>
  <p><strong>原生、轻量、本地优先的 Windows 功率监控与用电历史工具</strong></p>
  <p>
    <a href="https://github.com/JunGuZ/power-monitor/actions/workflows/ci.yml"><img src="https://github.com/JunGuZ/power-monitor/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-2B67DB?logo=windows&logoColor=white" alt="Windows 10 / 11" />
    <img src="https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white" alt="Rust 2021" />
    <img src="https://img.shields.io/badge/Storage-SQLite-003B57?logo=sqlite&logoColor=white" alt="SQLite" />
    <img src="https://img.shields.io/badge/License-MIT-22A06B" alt="MIT License" />
  </p>
  <p><a href="README.md">中文</a> · <a href="README.en.md">English</a> · <a href="docs/FAQ.md">FAQ</a> · <a href="CONTRIBUTING.md">参与贡献</a></p>
</div>

![PowerMonitor 宣传预览](docs/assets/social-preview.png)

PowerMonitor 是一个用 Rust 和原生 Win32 编写的 Windows 桌面功率监控工具。它不依赖 Electron，不需要账号或云端服务，所有读数、每日用电和历史曲线都保存在本机 SQLite 中。

它关心的是**把 Windows 能提供的读数如实展示出来**：电池放电时使用 Windows 报告的电池功率；交流供电或台式机场景使用可调的估算模型，并在界面上明确标注。驱动没有提供的 GPU 功率或温度会显示为 `—`，不会伪造一个 `0` 或用估算值冒充硬件读数。

> 截图使用演示数据，实际读数取决于硬件、驱动和使用场景。

## 核心特性

- **实时总览**：整机功率、今日用电、CPU 使用率、每块图形适配器的负载/功率/温度，以及近 10 分钟平滑功率曲线。
- **多显卡识别**：通过 DXGI 枚举硬件适配器，排除软件/虚拟显示器；按适配器 LUID 汇总 Windows PDH GPU Engine 负载，NVIDIA 显卡的功耗与温度优先来自 NVML，并支持匹配多块 NVIDIA 设备。
- **本地 SQLite 存储**：按分钟累计每日用电并计算峰值；额外保存 10 秒粒度的历史细节，用于放大查看。
- **自动日结**：按本地日期自动切分用电，跨午夜归入两天；休眠、关机或程序未运行的时间不会补算。
- **Argus 式历史浏览**：点击历史日期后，在曲线上拖动选区并点击「放大到所选」逐级放大，最小展示窗口为 10 分钟；支持悬停参考线与功率读数、重置视图。
- **托盘与开机自启**：关闭窗口可保留在系统托盘；支持开机自动启动、启动时隐藏到托盘，开机项写入当前用户 `HKCU\...\Run`，不需要管理员权限。
- **原生轻量**：单个约 2 MB 的 `exe`，使用 GDI/GDI+ 绘制界面，无运行时框架依赖。
- **隐私友好**：无网络请求、无遥测、无更新检查、无账号体系。

## 界面预览

### 实时总览

![实时总览](docs/assets/live-dashboard.png)

### 拖拽选区与放大

<table>
  <tr>
    <td width="50%"><img src="docs/assets/history-selection.png" alt="在历史曲线上拖拽选择区间" /></td>
    <td width="50%"><img src="docs/assets/history-hover.png" alt="悬停查看功率读数" /></td>
  </tr>
  <tr>
    <td align="center">拖拽选区，点击「放大到所选」</td>
    <td align="center">悬停显示参考线、时间与整机/显卡功率</td>
  </tr>
</table>

![放大到 10 分钟](docs/assets/history-zoom10.png)

### 设置与启动项

![设置页](docs/assets/settings.png)

## 快速开始

1. 前往 [Releases](https://github.com/JunGuZ/power-monitor/releases/latest) 页面下载最新的 `PowerMonitor-vX.Y.Z.exe`。
2. 放到任意目录后双击运行，支持 Windows 10 / 11 x64。
3. 右键系统托盘图标可以快速切换开机自启、启动隐藏等选项；也可以在「设置」页管理。

> 当前发布的可执行文件尚未做代码签名。Windows SmartScreen 可能提示“未知发布者”。你可以校验 Release 中的 SHA-256，或直接按下方说明从源码构建。

### 使用方式

- **实时总览**：查看当前整机功率、今日累计用电、CPU 使用率、显卡读数和近 10 分钟趋势。
- **用电历史**：查看 7 天 / 30 天以及更早周期的每日用电、峰值和记录时长；点击任意有记录的日期行进入当天详情。
- **当天详情**：
  - 默认展示全天曲线；
  - 在图表上按住鼠标左键拖动选择一段区间，点击浮出的「放大到所选」；
  - 可以继续在放大后的曲线上选择，最小窗口为 10 分钟；
  - 放大后右上角会出现「重置视图」；
  - 悬停到曲线上可查看该时刻的时间、整机功率和显卡功率读数。
- **设置**：
  - 开机自动启动：登录 Windows 后自动在托盘运行；
  - 启动时隐藏到托盘：手动启动也不弹主窗口；
  - 关闭窗口时保留在托盘：关闭按钮只隐藏窗口，托盘菜单「退出」才会完全退出；
  - 打开数据目录：直达本机 SQLite 所在文件夹。

## 功率口径与已知限制

PowerMonitor 是本地监测工具，不是经过校准的电表，也不适合用于计费或合规计量。请先理解以下口径：

| 项目 | 数据来源 | 说明 |
| --- | --- | --- |
| 整机功率（电池放电） | Windows 电池状态报告的放电功率 | 电池侧读数；插电时不代表墙插输入功率 |
| 整机功率（交流供电/台式机） | 模型估算 | 基础功耗 + CPU 负载功耗 + GPU 实测/估算；界面会标注“估算” |
| CPU 使用率 | `GetSystemTimes` | Windows 系统计时 |
| CPU 温度 | 暂未支持 | 当前不显示 CPU 温度 |
| 显卡枚举 | DXGI | 排除软件渲染和虚拟显示设备 |
| 显卡负载 | Windows PDH `GPU Engine` 计数器 | 将同一适配器的进程负载按引擎汇总，取最忙引擎 |
| 显卡功率 | NVIDIA NVML | 非 NVIDIA 显卡或驱动未提供时显示 `—` |
| 显卡温度 | NVML / 内核适配器性能数据（若驱动提供） | 驱动未提供时显示 `—` |
| 每日用电 | 采样功率按实际经过时间积分 | 仅统计程序运行期间，休眠/关机不计入 |

其他限制：

- 只在程序运行时采样，不是 Windows 服务，也不采集内核级数据。
- 不提供按进程的功率归因；显卡负载来自系统 GPU Engine 计数器，不等同于进程级硬件功耗。
- 历史详情的新采集数据为 **10 秒粒度**；v3.3.0 之前的旧数据只有分钟级归档，查看时会回退到分钟数据。旧版 2.x 仅保留日总量，不包含分钟/10 秒曲线。
- 目前实机验证以 **Windows 11 + AMD 核显笔记本** 为主。Intel、NVIDIA 以及双显卡/独显机型依赖对应驱动与接口，欢迎在 Issue 中反馈兼容性。
- 目前界面仅提供简体中文。

估算模型的环境变量（可选，主要供开发和高级用户校准）：

| 变量 | 默认值（笔记本 / 台式机） | 含义 |
| --- | --- | --- |
| `POWER_MONITOR_BASE_W` | `12` / `45` | 平台基础功耗（W） |
| `POWER_MONITOR_CPU_LOAD_W` | `38` / `95` | CPU 满载增量功耗（W） |
| `POWER_MONITOR_GPU_LOAD_W` | `35` / `120` | 无法取得 GPU 功耗时的满载估算（W） |
| `POWER_MONITOR_FORM_FACTOR` | 自动判断 | 设为 `laptop` 或 `desktop` 可覆盖形态判断 |

## 数据与隐私

- 数据位置：`%LOCALAPPDATA%\PowerMonitor\power.sqlite3`
- 应用不发起任何网络请求，不上传读数，也不包含遥测或账号系统。
- 只有在你开启「开机自动启动」时，才会写入：
  - 路径：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
  - 名称：`PowerMonitor`
  - 值：`"<当前程序路径>" --hidden`
- 卸载步骤：关闭开机自启并从托盘退出程序，删除可执行文件以及 `%LOCALAPPDATA%\PowerMonitor` 文件夹即可。
- 详见 [PRIVACY.md](PRIVACY.md) 与 [SECURITY.md](SECURITY.md)。

## 从源码构建

### 环境要求

- Windows 10 / 11 x64
- Rust stable（edition 2021）
- 一个可用于编译 bundled SQLite 的 C 编译器：
  - 推荐使用 **MSVC 工具链** + Visual Studio Build Tools（勾选“使用 C++ 的桌面开发”），同时提供 `rc.exe`；
  - 或使用 MinGW-w64 GNU 工具链（需要 `gcc` 和 `windres`）。
- 也可以使用 Zig 提供 C 编译器与资源编译器：设置 `POWER_MONITOR_ZIG` 为 `zig.exe` 的绝对路径。

### 构建命令

```powershell
git clone https://github.com/JunGuZ/power-monitor.git
cd power-monitor

cargo test
cargo build --release
```

产物位于 `target\release\power_monitor.exe`，可以按需重命名为 `PowerMonitor.exe`。

如果使用 GNU 工具链并且系统没有把 `windres` 放进编译环境，可以指定 Zig：

```powershell
$env:POWER_MONITOR_ZIG = "C:\tools\zig\zig.exe"
cargo build --release
```

> 说明：`build.rs` 需要把 `src/power-monitor.ico` 嵌入可执行文件。MSVC 环境默认调用 `rc.exe`；GNU 环境调用 `windres`；也支持 `POWER_MONITOR_ZIG` 或 `POWER_MONITOR_RESINATOR` 指定资源编译器。

## 项目结构

```text
power-monitor/
├─ src/
│  ├─ main.rs             # Win32 窗口、界面绘制、交互与设置页面
│  ├─ sensors.rs          # CPU / 显卡 / 电池采集与估算模型
│  ├─ storage.rs          # SQLite 归档、每日统计与历史查询
│  ├─ autostart.rs        # 当前用户开机启动项（HKCU Run）
│  ├─ power-monitor.ico   # 多尺寸应用图标
│  ├─ power-monitor.svg   # 图标矢量源文件
│  └─ power-monitor.rc    # Win32 图标资源定义
├─ build.rs               # 编译并嵌入图标资源
├─ docs/                  # 架构、FAQ、宣传素材与截图
├─ .github/               # Issue / PR 模板
├─ Cargo.toml
├─ Cargo.lock
├─ CHANGELOG.md
├─ CONTRIBUTING.md
├─ PRIVACY.md
├─ SECURITY.md
└─ LICENSE
```

## 测试

```powershell
cargo test
```

当前单元测试覆盖：

- 跨分钟、跨本地日期边界的能量积分与日切分；
- 休眠/异常时间间隔不补算；
- 分钟归档去重合并、10 秒归档写入与细粒度查询回退；
- 10 分钟滚动趋势保留与断档语义；
- 设置项 SQLite 持久化；
- GPU Engine 多进程/多引擎聚合；
- NVML UUID 与 Windows 适配器映射解析；
- 开机启动命令构造与注册表读写。

界面交互（拖拽选区、放大到 10 分钟、悬停读数、重置视图、窄窗口、托盘与设置开关）在发布前做了实际窗口验证；由于没有在仓库中内置 UI 自动化脚本，欢迎贡献跨机器、跨 DPI 的测试。

## 路线图（欢迎讨论，不构成承诺）

- 更多显卡厂商的原生功耗/温度数据源（AMD / Intel）；
- CPU 温度、CPU 封装功耗（可能需要可选的开源硬件监控后端）；
- 电价设置与每日/每月费用估算；
- 历史数据导出（CSV / JSON）与自动清理策略；
- 英文界面与其他语言；
- 更多笔记本、双显卡与台式机兼容性测试。

## 参与贡献

欢迎提交 Bug 报告、硬件兼容性反馈、文档改进和 Pull Request。开始之前请阅读：

- [CONTRIBUTING.md](CONTRIBUTING.md)
- [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)
- [SECURITY.md](SECURITY.md)
- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [docs/FAQ.md](docs/FAQ.md)

如果这个项目对你有帮助，欢迎点一个 Star，或把它分享给需要监控本地功耗的朋友。

## 致谢

- [Rust](https://www.rust-lang.org/) 与 [windows-sys / windows](https://github.com/microsoft/windows-rs)
- [rusqlite](https://github.com/rusqlite/rusqlite) 与 SQLite
- [chrono](https://github.com/chronotope/chrono)
- 所有提交 Issue、反馈硬件读数和改进文档的贡献者

## License

[MIT](LICENSE) © 2026 JunGuZ
