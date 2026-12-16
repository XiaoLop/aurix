# A4 接口与能力路由验收

2026-12-16 · Windows x64 · Rust GNU Release · [路线图](plugin-system-v3-roadmap.md) · [使用说明](../docs/plugins.md#截图翻译提供者) · [开发接口](../docs/plugin-development.md#翻译能力接口)

## 结论与证据

A4 四项改造已接通。验收采用隔离源码副本、独立数据目录、合成凭据和本地 Python Worker，未调用线上翻译。截图测试从已识别文本开始。

| 场景 | 证据 |
| --- | --- |
| 能力校验 | 拒绝未知 ID、版本、缺失命令和非法方法名。只允许 Python 后端导出一个 `text.translate@1` |
| 默认选择 | 只有一个内置提供者时自动使用。多个声明或单独的开发插件需要明确选择。数据库写入失败保留原选择，重新加载保留已选但禁用的插件。来源、命令和方法共同参与匹配 |
| 截图切换 | `a4_capture_follows_provider_and_stops_on_disable` 使用内置回显测试入口和公开示例。未选择时没有请求。选择后同一原文先得到 `echo:text`，切换后得到「本地 · text」。禁用后不提交新任务，仍可复制原文 |
| 开发目录 | `a4_development_provider_requires_consent_and_supports_cancellation` 验证未授权拒绝、授权后显式选择、进度、源语言与目标语言流消息、运行中取消、更新配置后再次成功、解除关联后不可用 |
| 窗口交接 | `moving_a_session_preserves_identity_and_only_closing_cancels_its_task` 记录一次打开，转为独立窗口再嵌回保留会话与任务。翻译组件测试拒绝迟到结果并复用运行中请求。面板专项验证表单和动作跨窗口保留 |
| JSON 与 Python | `test_plugin_a4.py` 使用真实 Worker 验证 live-form 设置、筛选和重置，以及 local-translate 普通命令与 RPC 共用配置。无需新增宿主工厂 |

## 内置入口与安装资源

[共享清单](../plugins/bundled.json) 同时提供保留 ID、默认快捷工具和安装资源目录。命令面板依据匹配等级、能力和快捷入口处理网址及文本附件。独立窗口、命令候选和快捷工具读取清单图标。文件路径图标仍回退为通用图标。

| 插件 | 入口与职责 | 对外能力 |
| --- | --- | --- |
| calculator | Python 响应式公式预览 | 无 |
| utilities | Python 七项转换预览 | 无 |
| translation | 原生面板和 Python 后端，普通与剪贴板命令共享快捷入口 | `text.translate@1`，保留内置服务选择 |
| qrcode | 原生独立窗口，空白、查询、正文和剪贴板入口 | 无 |

运行安装脚本的插件暂存函数，确认四个目录、清单 ID、Python 入口及环境文件排除。另在带中文和空格的临时目录使用虚拟环境解释器以隔离模式加载暂存的 SDK，成功运行计算器和本地模拟翻译。

## 自动化复验

使用 [GNU 环境脚本](../scripts/rust-gnu-env.ps1)，源码副本排除 `.env` 和 Python 缓存。设置 `AURIX_PYTHON` 为测试解释器、`AURIX_DATA_DIR` 为临时路径。扫描计时使用未创建的新目录。

| 命令 | 结果 |
| --- | --- |
| `cargo build --release --locked` | 工作树构建通过 |
| `cargo test --workspace --release --locked` | 主程序 150、SDK 2、翻译 5 项通过，默认跳过 26 项 |
| `cargo test --release --locked -- --ignored plugins:: ui::palette:: a4_capture --skip a0_ --test-threads=1` | 19 项通过 |
| `python -B -m unittest discover -s python/tests` | 仓库虚拟环境 9 项通过 |
| `uv run --no-project --with jsonschema python scripts/check_plugin_schema.py` | 9 份有效和 15 份无效清单符合预期 |
| `cargo test --release --locked a0_registry_and_preview_timings -- --ignored --nocapture` | 20 次扫描与预览 |
| `pwsh -NoProfile -File scripts/benchmark_palette.ps1 -Samples 20` | 20 轮独立进程，每轮检查 Worker 在宿主退出后 5 秒内退出 |

## 性能

首轮 A4 冷预览和扫描超过 [A3 历史值](plugin-system-a3-acceptance.md) 的 10% 复测线。在同一机器上依次导出 A3（3320318）和 A4（ad905bf），按相同方法复测。切换版本时 Cargo 曾复用 A3 测试程序，因无法解析新版清单而中断。已排除这次采样，重新编译并先验证 A4 专属测试通过。每批 20 轮，预览含 120 ms 输入防抖。

| 指标 | 首轮 A4 P95 | 同期 A3 P95 | 复测 A4 P50 | 复测 A4 P95 |
| --- | ---: | ---: | ---: | ---: |
| 启动到可搜索，ms | 182.17 | 150.79 | 143.11 | 154.43 |
| 首帧，ms | 103.39 | 96.24 | 89.81 | 94.58 |
| 首次预览，ms | 546.32 | 538.05 | 528.83 | 546.18 |
| 热预览，ms | 124.97 | 124.76 | 123.65 | 126.03 |
| 空闲工作集，MiB | 30.90 | 30.92 | 30.92 | 31.07 |
| 扫描到匹配，ms | 49.98 | 32.26 | 30.18 | 35.21 |

相比同期 A3，复测 A4 扫描 P95 增加约 9.1%，冷预览增加约 1.5%，各指标增幅均低于 10%。同期 A3 冷预览和扫描也明显高于此前记录的 274.61 ms 和 6.97 ms。历史差异的具体原因未确定，无法据此推断实际桌面启动速度。基准只测四插件和计算器预览，不包含 OCR 或线上翻译。

## 未覆盖项与回退

- 尚未完成 `make dev` 真实桌面手测或干净 Windows 用户环境的安装验收。默认跳过项中仍有 5 项依赖系统桌面、外部程序或 OCR 资源，涉及快捷方式启动、滚动截图、原生预览、OCR 和完整截图翻译。
- 未验证火山或 Azure 线上服务。取消会阻止旧结果回填，无法撤回已发送到服务端的文本。开发插件仍以当前用户身份运行。
- 回退到 A3 时应同步回退内置清单、宿主和打包脚本。先备份设置数据库，旧版本保存生命周期状态可能丢弃新增选择字段。升级后重新核对提供者，再进行截图翻译。
