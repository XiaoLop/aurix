# XL Tools

XL Tools 是用 Rust 和 egui/eframe 编写的 Windows 桌面工具。顶部命令面板用于搜索并启动应用、打开系统入口和执行本地插件。左侧应用栏用于固定常用应用，右侧资源架展示状态卡片和资源布局。

## 快速开始

安装 GNU Make、Rust 和 Windows 链接工具后，在仓库根目录运行：

```powershell
make dev
```

Windows GNU 目标需要在 `PATH` 中提供 MinGW-w64 工具，例如 `dlltool.exe` 和 `as.exe`。Windows MSVC 目标需要 Visual Studio C++ Build Tools 和 Windows SDK。再次运行开发命令前，可用 `Ctrl+Q` 退出当前实例。

- `Alt+X` 全局显示或收起三个窗口，`Esc` 收起，`Ctrl+Q` 退出。
- 用 `↑` / `↓` 高亮结果，再用 `Enter` 执行，也可以直接点击结果。
- 输入 `vs` 或 `vscode` 搜索 Visual Studio Code，输入 `sz` 搜索设置，输入 `gj` 或 `cq` 搜索关机或重启。程序会在执行电源操作前再次确认。
- 将 `.lnk`、`.url` 或 `.exe` 拖入左侧应用栏，即可固定应用或快捷方式。

## 启用 Python 插件

使用 Python 3.12 或以上版本，在仓库根目录执行：

```powershell
python -m venv .venv
.\.venv\Scripts\python.exe -m pip install -e .\python -r .\plugins\pdf-tools\requirements.txt
make dev
```

将一个 PDF 拖入命令面板可选择「提取 PDF 文本」。粘贴一张图片可选择「查看图片尺寸」。也可以用 `XL_TOOLS_PYTHON` 指定已安装相关依赖的 Python 解释器绝对路径。

## 项目文档

- [窗口与操作](docs/windows.md)
- [目录结构与运行数据](docs/project-structure.md)
- [本地命令插件](docs/plugins.md)
- [命令插件设计计划](plans/04-command-plugins.md)
