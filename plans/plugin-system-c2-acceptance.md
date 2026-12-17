# C2 · WebView2 独立窗口验收

2026-12-17，Windows x64。基线为 C1 的 8d14b0b。范围为 detached 模式，见[开发指南](../docs/plugin-webview.md)和[路线图](plugin-system-v3-roadmap.md)。

## 实现与边界

- 清单、Schema、CLI、归档校验、开发目录与安装扫描接受纯页面和 Python 后端。新增 web-clock 与 web-json。页面从扫描时的静态文件快照读取，资源按路径和 MIME 白名单响应，默认返回 403。资源合计最多 16 MiB，未打开时不创建浏览器。
- 主程序核对授权、命令、方法、会话令牌和请求序号。每个窗口有自己的宿主子进程、STA、插件来源和随机资料目录。子进程只在固定顶层入口注入 SDK，同时检查事件与当前页面来源。匿名管道传递页面快照与请求响应。队列有界，过载撤销会话。Python 仍使用现有 Worker，不向 JS 暴露凭据 API。
- 禁用、重载、更新、回退、卸载及退出均撤销会话。AURIX_DISABLE_WEBVIEW=1 在扫描注册时拦截页面插件，避免安装校验把关闭功能误判为包损坏。运行时可按需加载，未安装时提示安装或更新。
- 原进程内方案 12 轮句柄从 246 增至 259，等待 BrowserProcessExited 后仍增长，未确定单个句柄来源。改为每窗口启动当前 EXE 的独立模式，以作业对象约束进程生命周期。早期安装布局遇到 Windows 共享冲突 32。现先等待浏览器进程退出，再由主进程释放作业并重试清理。持久占用写诊断，下次首次打开时检查专用标记和路径后重试。
- 发行包分发 Microsoft.Web.WebView2 1.0.4402.50 中的 x64 WebView2Loader.dll、LICENSE 与 NOTICE。DLL Authenticode 有效，SHA-256 为 AAB9CEDC175F7C4173A864E4D8B5708CCDE7A2BD5FD07EA7365E85944E6AAFF3。系统提供 Evergreen Runtime。目标机无需 Node.js、uv、系统 Python 或实验用 WinForms 适配器。

## 复测方式

使用项目 Rust GNU 工具链，在每次集成或基准测试前指定独立、尚不存在的 AURIX_DATA_DIR。避免与日常数据混用。常规回归使用开发解释器和项目 python 目录。

~~~powershell
cargo test --workspace --release --locked
.venv/Scripts/python.exe -m unittest discover -s python/tests
uv run scripts/test_plugin_cli.py
uv run --no-project --with jsonschema==4.26.0 python scripts/check_plugin_schema.py
$env:AURIX_C2_FIXTURES = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
python scripts/webview_lab/c2_fixtures.py $env:AURIX_C2_FIXTURES
$env:AURIX_C2_CYCLES = '12'
$env:AURIX_DATA_DIR = Join-Path $env:TEMP ("C2 中文 " + [guid]::NewGuid())
cargo test --release --locked --bin aurix c2_installed_windows -- --ignored --nocapture
~~~

安装布局另用 cargo test --release --locked --features packaged --bin aurix --no-run。把测试 EXE 复制到临时 payload，与 python、plugins、ocr、webview2 同级。清除 AURIX_PYTHON、XL_TOOLS_PYTHON、PYTHONPATH，将 PATH 限为 System32，换新数据目录，执行该 EXE 的 c2_installed_windows --ignored --nocapture。测试用例故意在更新指针切换前触发一次被捕获的 panic，需以最终测试结果及旧版重启断言判断。运行时缺失用不存在的固定 Runtime 目录触发真实加载错误 0x80070002，不卸载系统组件。

### 正式窗口进程复测

在仓库根目录执行以下命令，参数指向带有 webview2 子目录的发布布局中的程序。

~~~powershell
python scripts/webview_lab/c2_release.py "发布目录/aurix.exe"
~~~

本次运行通过。脚本只对子进程设置不存在的 WEBVIEW2_BROWSER_EXECUTABLE_FOLDER，确认返回错误并以非零状态退出，实测为 0x80070002。随后恢复默认发现方式，连续两次打开时钟，核对页面请求的会话和参数，按随机标题定位窗口并核对所属 PID。在保持输入管道打开时发送 WM_CLOSE，两轮均收到 closing 且进程正常退出。该脚本直接驱动窗口进程，未验证主界面弹窗或实际鼠标点击。

## 结果

| 检查 | 结果 |
| --- | --- |
| Rust | 工作区 Release 默认 165 通过，32 默认忽略。另跑 22 项扩展、2 项 A0 基准及 C2 实窗测试。余 7 项为快捷方式、滚动截图、缩略图、两项 OCR、B3 专用离线夹具与 C1 实验适配器，本轮未重复运行 |
| Python 和 CLI | Python 9、CLI 15 通过。Schema 的 11 份正例和 21 份反例符合预期 |
| 功能回退 | 子进程独立设置功能开关，两个页面示例报告不兼容，uppercase 保持可用。缺失 Runtime 的初始化失败后可继续打开两个页面 |
| 发布布局 | 临时中文和空格数据路径，嵌入式 Python，真实 WebView2。并发打开时钟和编辑器、主题切换、存储隔离、弹窗与 fetch 阻断、剪贴板策略、未知方法与超限消息、结构化流、取消和重试均通过 |
| 更新恢复 | 禁用后拒绝重开。1.0.0 更新中断后仍可运行 1.0.0，重试加载 2.0.0，再回退 1.0.0。卸载编辑器、重启时钟、退出后无会话目录。中断使用故障注入 |
| 资源 | 发布布局全程 153.47 秒。回退后连续 12 轮打开编辑器、执行、取消、重试和撤销，逐轮主进程句柄均为 145，临时资料目录数均为 0，未强制垃圾回收。另验证启动时回收带标记的残留目录。该短测无法证明数小时内存稳定性 |
| 正式 EXE | packaged Release 通过。单独用正式 EXE 的窗口入口和临时时钟页面验证实际管道、SDK 请求及关闭。完整生命周期使用 packaged 测试 EXE。Inno Setup 6 已在临时目录生成 x64 安装器，发布目录不含测试 EXE。 |

### 未打开页面时的性能

沿用 A0 脚本，各 20 次，表中为 P95。首次单独复测可搜索 260.15 ms、冷预览 634.18 ms，明显高于 C1 历史数据。因此安装器构建结束后，依次使用保留的 C1 测试 EXE（3c6e4e532e830b78）与 C2（3c66837c0670122c），仅替换 benchmark_palette.ps1 的测试程序选择步骤，使用同一解释器和同一套内置插件。扫描另跑 a0_registry_and_preview_timings。

| 指标 | C1 历史复测 | C1 本次对照 | C2 本次对照 |
| --- | ---: | ---: | ---: |
| 可搜索 ms | 99.62 | 233.34 | 215.92 |
| 扫描匹配 ms | 7.86 | 31.73 | 32.87 |
| 冷预览 ms | 288.52 | 592.26 | 543.58 |
| 热预览 ms | 123.31 | 126.42 | 124.80 |
| 工作集 MiB | 31.93 | 32.00 | 32.00 |

本轮同机对照仅扫描增加约 3.6%，未发现相对 C1 超过 10% 的新增退化。两版绝对耗时均明显高于历史值，原因未确认，需在稳定负载下继续跟踪启动和文件扫描。该基准没有加载第三方页面资源，不覆盖安装大量 WebView 插件时的内存开销。

## 发布前人工检查

当前使用隔离发布布局，未运行正式安装器或更改用户关联。仍需干净 Windows 用户实装、无 Runtime 机器的提示和恢复、make dev 主界面快捷键与焦点、原生中文候选窗、用户手势剪贴板、多屏 DPI 和长时间运行实测。现有策略不能提供不可信 Python 或恶意页面的安全沙箱。嵌入模式和跨窗口交接未开放。
