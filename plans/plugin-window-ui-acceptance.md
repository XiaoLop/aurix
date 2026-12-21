# WebView 插件窗口与组件验收记录

本次基于 `63ac33a`，在 Windows x64 开发构建和本机 WebView2 Runtime 上验证。接口和迁移示例见[插件窗口与内置组件](../docs/plugin-window-ui.md)。[旧版样本](../scripts/webview_lab/legacy)固定保留三个 1.0.0 示例，当前示例与两类新模板启用默认样式。

## 窗口实测

显示器报告 120 DPI（125%）。表中清单尺寸为逻辑像素，内容尺寸取自页面 `innerWidth` 和 `innerHeight`，单位为 CSS 像素。

| 旧包 | 清单整窗 | 原系统标题栏下的内容区 | 统一外壳下的内容区 |
| --- | --- | --- | --- |
| 固定时钟 | 480 × 320 | 464 × 281 | 479 × 283 |
| JSON 树形编辑器 | 默认 900 × 600 | 884 × 561 | 891 × 563 |

旧包在当前屏幕上没有损失可用空间。其他显示器受工作区上限约束。文本工具箱的 JSON 窗口单独验证了 720 × 510、最大化、还原和最小尺寸。

使用开发构建的窗口子进程加载示例资源并传入测试文本，用 Win32 抓取该窗口。点击链接查看原始截图。

| 截图 | 观察结果 |
| --- | --- |
| [默认深色](plugin-window-ui/dark.png) · [旧版内容](plugin-window-ui/legacy-tools.png) | 两版共用标题栏和窗口按钮，旧版保留原有字号、边框和工具栏 |
| [最小浅色窗口](plugin-window-ui/narrow.png) | 320 × 240 下仍能访问标签、执行、清空，文本区独立滚动 |
| [关闭确认](plugin-window-ui/dialog.png) | 继续编辑获得初始焦点，遮罩限于当前内容区，底部操作保持原位 |
| [固定时钟](plugin-window-ui/clock.png) | 保留最小化和关闭，未提供最大化按钮 |

## 测试结果

开发构建成功。Rust 工作区 196 项通过，默认忽略 40 项，其中下列 9 项单独运行通过。CLI 17 项通过，Schema 校验接受 12 份合法清单，拒绝 24 份非法清单。JavaScript 语法及 Git 空白检查通过。

| 专项 | 验证范围 |
| --- | --- |
| `ui_close_and_save` | 原生按钮、角落和标题栏命中、最大化还原、重复关闭合并、拒绝新命令、取消、Python 模拟保存失败及成功重试。另一个实例保持运行 |
| `ui_timeout_prompt` | 测试提前触发截止时间，在真实系统提示中先返回编辑，再强制关闭。中止信号送达，迟到的同意不能关闭旧会话。正式超时为 60 秒 |
| `ui_replace_at_capacity` | 四窗满额下旧窗口拒绝替换、重复请求、同意后启动一次、刷新插件时取消待处理替换。独立单元测试覆盖命令历史与输入清除时机 |
| `ui_modes_and_components` | 省略字段及三种显式样式的样式表数量，默认控件尺寸，错误关联、清空、忙碌、弹窗焦点与取消、并行加载、提示到期、标签切换和销毁。四个窗口均运行原生 JS、Vue 3 和 React 18 的测试，验证重复挂载卸载和浮层布局隔离 |
| `ui_style_fallback` | 用页面 CSP 拦截浮层样式，确认返回取消，警告可关闭，输入仍保留。固定窗拒绝系统最大化命令，未订阅关闭时直接退出 |
| `multi_window_router` | 连发命令复用同一窗口，拒绝覆盖保留标签和草稿，成功切换不改 URL，页面内切换不改宿主命令。四窗上限、最小化恢复与重载清理正常 |
| `multi_window_python` | 共享后端的多个窗口按实例接收结果，处理器抛错后仍可切换，关闭一个窗口不影响另一个窗口调用 |
| `multi_window_import` | 本地打包并安装文本工具箱 1.0.0，升级 1.1.0，再回退 1.0.0。每步重新加载并比对清单和资源数 |
| `c2_installed_windows` | 缺失运行时、主题、RPC、禁用、更新中断、升级、回退、卸载与退出。三轮回收后测试进程句柄数均为 154，临时浏览目录清空 |

## 复测步骤

在项目根目录准备好 Rust、uv、项目 Python 环境和 WebView2 Runtime。下列命令中的 npm 包只用于框架集成测试，安装到独立临时目录。省略 npm 和 `AURIX_TEST_NODE_MODULES` 时，组件测试仅检查原生 JS。每项专项使用独立的全新数据目录。

~~~powershell
cargo build --locked
cargo test --workspace --locked
uv run scripts/test_plugin_cli.py
uv run --with jsonschema scripts/check_plugin_schema.py

$env:AURIX_PYTHON = (Resolve-Path .venv/Scripts/python.exe).Path
$env:PYTHONPATH = (Resolve-Path python).Path
$lab = Join-Path $env:TEMP ("aurix-ui-" + [guid]::NewGuid())
$env:AURIX_C2_FIXTURES = Join-Path $lab 'fixtures'
& $env:AURIX_PYTHON scripts/webview_lab/c2_fixtures.py $env:AURIX_C2_FIXTURES
npm install --prefix $lab --ignore-scripts vue@3.5.48 react@18.3.1 react-dom@18.3.1
$env:AURIX_TEST_NODE_MODULES = Join-Path $lab 'node_modules'
$cases = @(
    'ui_close_and_save', 'ui_timeout_prompt', 'ui_replace_at_capacity',
    'ui_modes_and_components', 'ui_style_fallback', 'multi_window_router',
    'multi_window_python', 'multi_window_import', 'c2_installed_windows'
)
foreach ($case in $cases) {
    $env:AURIX_DATA_DIR = Join-Path $lab $case
    cargo test --locked $case -- --ignored --nocapture
    if ($LASTEXITCODE) { throw "$case failed" }
}
~~~

旧包测试会主动引发并捕获 `simulated update interruption`。结果以最终断言及退出码为准。回退宿主前应先恢复兼容插件包，恢复旧内容样式和恢复系统标题栏是两项独立操作。

## 未覆盖的发布检查

100%、150%、200% 只运行了命中区域计算测试。仍需在相应显示器上验证跨屏拖动、贴靠、圆角与系统菜单。屏幕阅读器、真实键盘全流程、减少动画设置和原生控件创建失败时的系统标题栏回退未逐项实测。本次未制作安装程序。
