# Contributing to PowerMonitor

感谢你有兴趣参与 PowerMonitor。无论是 Bug 报告、硬件兼容性反馈、文档修订、翻译还是代码贡献，都非常欢迎。

## 参与之前

- 请先搜索已有 Issue，避免重复报告。
- 对于较大的功能改动，建议先开 Issue 讨论目标和实现方式，再提交 Pull Request。
- 安全问题请不要公开提交可利用细节，按 [SECURITY.md](SECURITY.md) 中的方式私下报告。

## 开发环境

- Windows 10 / 11 x64
- Rust stable（edition 2021）
- 参考 [README.md](README.md#从源码构建) 配置 MSVC Build Tools 或 MinGW-w64；也可以使用 Zig 作为 C/资源编译器。
- 建议安装 `rustfmt`：`rustup component add rustfmt`

常用命令：

```powershell
cargo fmt --check
cargo test
cargo build --release
```

## 提交 Pull Request

1. 从主分支创建独立分支，保持改动聚焦。
2. 遵循现有代码风格：先运行 `cargo fmt`，再运行 `cargo test`。
3. 涉及硬件采集或存储逻辑时，请补充对应单元测试，或说明无法自动测试的原因与手工验证步骤。
4. 涉及 UI 改动时，请在 Windows 10/11 实际窗口下检查标准窗口和最小窗口尺寸，并附上改动前后截图。
5. 不要提交 `target/`、本地 `*.exe`、数据库文件、私人截图或未脱敏的系统路径。
6. 如果改动会影响功率口径、数据表结构或兼容性，请同步更新文档与 `CHANGELOG.md`。
7. 提交信息请使用简洁的祈使句，说明“为什么改”而不只是“改了什么”。

## 设计约束

- 保持**本地优先**：不要引入遥测、远程更新检查、账号系统或默认网络请求。
- 不伪造硬件读数：驱动/接口无法提供的值继续使用 `None` 并显示 `—`。
- 明确区分实测与估算：电池侧读数、模型估算、GPU 遥测不能混为“精确功耗”。
- 优先使用 Windows 官方 API 和已经引入的 crate；添加新依赖前请在 Issue/PR 中说明必要性和许可证。
- 保持发布包轻量，不引入 WebView/Electron 等运行时。

## 硬件兼容性反馈

如果某块显卡、笔记本或电池的读数异常，请在 Issue 中尽量提供：

- 应用版本（如 `v3.3.0`）
- Windows 版本与 CPU/GPU 型号、显卡驱动版本
- 设备形态：笔记本或台式机；使用电池还是外接电源
- 界面截图（请隐藏个人信息）
- 实际读数与预期差异；是否显示 `—`、0、异常跳变或缺失曲线

当前项目没有内置日志系统，因此截图和复现步骤尤其重要。

## 文档与翻译

文档使用 Markdown。中文是主语言，英文 README 为辅助入口。内容请保持准确、克制，不夸大测量精度或兼容性；新功能应注明限制与数据口径。

## 许可证

提交贡献即表示你同意以 [MIT License](LICENSE) 授权你的贡献，并确认你有权这样做。
