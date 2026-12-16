# A0 插件基线与回归记录

2026-12-16 · AURIX 9d9d46c · [改造计划](plugin-system-v3-roadmap.md)

## 内置行为快照

以下为清单与代码核对结果。共 4 个插件、14 条命令。表中省略插件 ID 前缀，持久键为 `command:插件ID/命令ID`。

| 插件 | 命令 | 无附件触发与行为 |
|---|---|---|
| calculator | calculate | 非空公式字符集，支持全角符号。防抖 120 ms 后调用 Python，成功复制后清除公式 |
| utilities | unit、base、timestamp | 首词分别为 /unit、/base、/ts 或 /tsms，响应式预览 |
| utilities | base64、url、json、color | 首词分别为 /b64 或 /base64、/url、/json、/color，响应式预览 |
| translation | translate | 含字母类字符（含中文），主动调用，原生界面与 Python 后端，支持嵌入和独立窗口 |
| qrcode | generate | 生成二维码、二维码、qrcode 或拼音命中，打开空白独立面板 |
| qrcode | generate-from-query | /qr 加参数，独立面板使用去掉前缀后的内容 |
| qrcode | generate-from-text | 含字母或数字的文本作为兜底，保留原文 |
| translation | translate-clipboard | 仅一个文本附件，空查询或匹配翻译，取附件内容 |
| qrcode | generate-clipboard | 仅一个文本附件，空查询或匹配二维码别名，取附件内容 |

- 注册表按目录名、清单顺序扫描，非空输入标题匹配优先。面板依次考虑标题匹配、使用加权降序、文本兜底靠后、翻译优先。普通命令与兜底分组，响应式命令有结果才展示。仅输入斜杠前缀时展示帮助，选中填入主别名和空格。
- 工具架入口为 `translation/translate` 和 `qrcode/generate`，独立打开保留草稿和附件。空查询附带网址时优先打开再生成二维码，英文文本时优先翻译，再显示可用的搜索和二维码。截图翻译将当前可编辑的 OCR 文本送至 `translation/translate`。
- 相关测试见 [面板](../src/ui/palette.rs)、[独立窗口](../src/ui/palette/commands/session_tests.rs)、[截图](../src/ui/capture_result.rs)。

## 回归与关闭条件

| 场景 | A0 断言 | 后续验收 |
|---|---|---|
| [清单扫描](../src/plugins/tests.rs) | 冻结的 V1 计算器和 V2 翻译与损坏 JSON 共存，只有坏项报错 | A1 改为旧字段明确报错，添加合法新清单共存用例 |
| 仅修改 helper.py | 加载前后插件仍相等，重载比较漏报 | A2 改为只重启受影响 Worker，执行返回新值 |
| 普通别名在 /upper 前 | 面板帮助填入 plain 加空格 | A1 改为填入 /upper 加空格 |
| [视口切换](../crates/aurix-plugin-translation/src/lib.rs) | 分离后换输入，取消旧任务，迟到响应无效，新响应可显示 | 保留此断言，同时保留同输入跨视口复用测试 |
| [共享环境损坏](../python/tests/test_plugin_baseline.py) | 格式错误阻断计算器，修复后同进程重试成功，已实测 | A3 改为无关插件不受影响 |

A0 四项 Rust 测试均通过。A1 开始后，混合别名断言已更新为 /upper 加空格，测试名改为 a1_slash_guide_prefills_first_slash_alias。

## 性能实测与复现

Windows NT 10.0.26300，Intel64 Family 6 Model 183，Python 3.12.10。直接运行仓库 Python 源码，隔离模式，临时目录，无用户配置文件，计算器输入 1+2。每轮新进程首次请求包含启动和模块加载，随后同进程连续调用 10 次。按升序向上取整分位，不含 UI、防抖和宿主调度。

| 指标 | 样本 | P50 | P95 |
|---|---:|---:|---:|
| Worker 冷启动到首结果 | 20 | 97.357 ms | 106.8392 ms |
| 热调用往返 | 200 | 0.0517 ms | 0.1189 ms |
| 每轮结束时单个空闲 Worker 工作集 | 20 | 16.4961 MiB | 16.5938 MiB |

每轮保留 1 个直接子进程，关闭标准输入后 20 个均在 5 秒内正常退出。未统计整机进程。

## Windows Rust 构建与验收

本机 Cargo 和 rustc 在工作树 target 和默认临时目录写入均出现 Windows 错误 5。工作树 ACL 允许当前用户修改，未确定具体拦截来源。将构建产物和临时文件放在 E 盘工具目录下的独立子目录，使用现有 LLVM-MinGW 和 GNU Rust 1.100.1 后构建通过。无需修改系统权限或全局配置。

以下为本机路径。用新的 PowerShell 7.3+ 会话在项目根目录执行，其他机器按实际情况替换可写构建路径前缀和 LLVM-MinGW 的 bin 路径。脚本仅影响当前会话。

```powershell
. ./scripts/rust-gnu-env.ps1 -BuildRoot E:\env\rust\aurix-4854 -ToolchainBin E:\env\rust\aurix-80c2-llvm\llvm-mingw-20261104-ucrt-x86_64\bin
$env:PYTHONPATH = "$PWD/python"
$env:AURIX_PYTHON = (Get-Command python.exe).Source
$env:AURIX_DATA_DIR = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
python -B -m unittest discover -s python/tests
python -B python/tests/test_plugin_baseline.py
cargo test --workspace --release a0_
cargo test --workspace --release a1_
cargo test --release a0_registry_and_preview_timings -- --ignored --nocapture
./scripts/benchmark_palette.ps1
```

[进程基准](../scripts/benchmark_palette.ps1)启动 20 个独立 release 测试进程，逐轮新建临时目录，复制 4 个内置插件，空应用索引、空使用历史，无真实 .env。启动计时从创建进程前至注册表可用且首个 egui 面板帧完成。每轮依次输入 1+2 和 2+2，测到绘制帧结束且首个响应式候选数值正确。包括 120 ms 防抖，帧间休眠 1 ms。第二次结果返回后 100 ms 采集进程工作集。

| 指标（各 20 次） | P50 | P95 |
|---|---:|---:|
| 启动测试进程至面板可搜索 | 47.763 ms | 56.079 ms |
| 首次输入至预览 | 298.648 ms | 322.822 ms |
| 热输入至预览 | 122.651 ms | 123.185 ms |
| 空闲面板与 Worker 合计工作集 | 30.77 MiB | 30.94 MiB |
| 单独扫描注册表至首次匹配 | 1.1412 ms | 1.7086 ms |
| 单独热预览至状态更新 | 122.2902 ms | 122.8356 ms |

后两行来自同进程的 a0_registry_and_preview_timings，测量期间未绘制。单独冷预览一次为 328.3241 ms。进程基准每轮监测 1 个宿主和 1 个计算器 Worker，20 轮退出后 5 秒内均无这两个进程残留。另用 1 秒测试超时验证 Worker 空闲回收和重新启动。

A0 按插件宿主范围验收。测试机存在正在使用的单实例 AURIX，未退出或激活该实例。这里的启动指标不含桌面窗口、托盘、全局热键、应用索引和屏幕合成，不能当作完整桌面启动时间。后续对比应沿用同一口径。

A1 第一批验证在不含 .env 的临时源码副本中执行，使用独立 AURIX_DATA_DIR。默认 Rust 工作区测试 139 项通过，20 项默认忽略。另运行其中 13 项插件和面板集成测试，全部通过。Python 单测 6 项通过。其余默认忽略项包括单列的两个基准和五项桌面、OCR 等专项测试。
