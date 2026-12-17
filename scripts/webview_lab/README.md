# C1 · 本地 JSON 树形编辑器

本页的 C1 原型仅供 Windows x64 技术验证。正式插件请参阅 [C2 开发指南](../../docs/plugin-webview.md)，正式版窗口进程复测见 [C2 验收记录](../../plans/plugin-system-c2-acceptance.md)。本目录无需 Node.js。请只用合成数据测试。

## 运行

使用配置好项目 Rust 工具链的 PowerShell 7，先在仓库根目录运行 `uv sync --locked`。需要 Windows .NET Framework 4.8 的 x64 C# 编译器及 Edge WebView2 Runtime。脚本首次从 NuGet 下载固定版本 Microsoft.Web.WebView2 SDK，校验 SHA-256 后解压至本次实验目录。默认使用项目 .venv 解释器。

```powershell
./scripts/webview_lab/run.ps1 -Mode Manual
./scripts/webview_lab/run.ps1 -Mode Auto -Cycles 12
./scripts/webview_lab/run.ps1 -Mode Missing
```

- **Manual** 打开启动器，点「打开 JSON 编辑器」才创建 WebView。左侧修改 JSON，Ctrl+Enter 格式化，右侧折叠树节点。关闭编辑器后可重新打开，关闭启动器结束测试。仅在当前窗口保留输入。原型禁止常规复制、粘贴、拖入和外部导航。建议用系统拼音输入法核对候选窗定位、回车选词、组合期间的快捷键和切换焦点。修改源文本时旧的解析结果不会覆盖新内容。
- **Auto** 会在本机打开、聚焦并自动关闭真实窗口。测试只向原型自身注入合成事件，不发送全局按键。每轮执行中文组合事件、RPC 进度与流、主动取消、重试、剪贴板事件、弹窗与跨站导航、任务执行中关窗。控制台显示报告路径。每四轮对测试适配器进行一次诊断性 GC，详细口径见[验收记录](../../plans/plugin-system-c1-acceptance.md)。
- **Missing** 通过不存在的固定运行时路径触发 SDK 缺失分支，不卸载或修改系统 WebView2。

## 数据流与限制

```text
ui/editor.js → WebView2 WebMessageReceived → Lab.cs → 标准输入输出管道
    → Rust Gate → Registry::call → Python Worker → editor.py METHODS.inspect
    ← progress / stream / result / error / cancelled
```

只映射 ui 目录中的三个静态文件。Rust 测试生成独立插件目录，启动脚本指定全新用户数据目录。适配器每次启动创建随机浏览器资料目录，整次运行结束时尝试删除。测试报告、编译产物和 SDK 缓存在临时目录中。原型未提供文件保存、通用 JS SDK、第三方页面或密钥接口。JSON 格式化不保证保留重复键、数值精度和原始排版，勿用于生产数据。
