# WebView 多窗口验收记录

本次在 Windows x64 开发构建上验证了[文本工具箱](../examples/web-tools/plugin.json)。三个窗口定义使用同一份 HTML，四条命令由内存路由分发。开发接口与手动试用步骤见[WebView 插件指南](../docs/plugin-webview.md#多窗口和内存路由)。

## 验证结果

| 检查 | 观察结果 |
| --- | --- |
| 常规测试 | Rust 工作区 191 项通过，默认跳过 35 项。以下四项专项测试另行运行 |
| 清单和工具链 | CLI 17 项通过。Schema 接受 12 份合法样例，拒绝 21 份非法样例。窗口重复 ID 和引用检查另由 CLI 与 Rust 覆盖 |
| `multi_window_import` | CLI 打包后，宿主在隔离目录中预览、安装、重新加载，清单与源码一致，页面资源只有一份 HTML、一份 CSS 和一份 JS |
| `multi_window_router` | 启动时连发三条命令只产生一个 JSON 窗口。拒绝覆盖后草稿保留，后续切换成功且 URL 未变。两个编辑器输入独立。满额时拒绝第五窗，能还原最小化的 JSON 窗口。关窗后可补开，仅改路由后重载可回收全部实例及临时资料 |
| `multi_window_python` | 两个窗口共用 Python 后端，慢请求返回原窗口。处理器抛错后可继续切换，同一路由可接收新输入。关窗取消在途请求后，另一窗口仍可完成新调用 |
| `c2_installed_windows` | 旧 WebView 包的主题、RPC、禁用、更新中断、升级、回退、卸载及退出通过，默认完成三轮回收 |

## 如何复测

在仓库根目录使用已配置 Rust 工具链、uv 和 WebView2 Runtime 的 PowerShell，先准备项目 Python 环境。使用可写的构建目录、临时目录和 uv 缓存。专项测试会打开真实窗口，必须逐项使用不同的全新数据目录。

~~~powershell
cargo build --locked
cargo test --workspace --locked
uv run scripts/test_plugin_cli.py
uv run --with jsonschema scripts/check_plugin_schema.py

$env:AURIX_PYTHON = (Resolve-Path .venv/Scripts/python.exe).Path
$env:PYTHONPATH = (Resolve-Path python).Path
$env:AURIX_C2_FIXTURES = Join-Path $env:TEMP ("fixtures-" + [guid]::NewGuid())
python scripts/webview_lab/c2_fixtures.py $env:AURIX_C2_FIXTURES
foreach ($case in 'multi_window_import','multi_window_router','multi_window_python','c2_installed_windows') {
    $env:AURIX_DATA_DIR = Join-Path $env:TEMP ("aurix-test-" + [guid]::NewGuid())
    cargo test --locked $case -- --ignored --nocapture
    if ($LASTEXITCODE) { throw "$case failed" }
}
~~~

旧包回归中的 `simulated update interruption` 是测试主动触发并捕获的更新中断。以最终断言和进程退出码为准。测试范围为开发宿主和本地插件包，未制作或发布 Windows 安装程序。
