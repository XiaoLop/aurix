# <img src="assets/logo.png" width="48" height="48" align="center" alt=""> AURIX

AURIX 是用 Rust 和 egui/eframe 编写的 Windows 桌面工具。顶部命令面板用于搜索并启动 Windows 应用、打开系统入口和执行本地插件。左侧应用栏用于固定和启动常用应用，右侧资源架用于固定和打开文件、文件夹。程序也提供区域截图、悬浮贴图和本地 OCR。

## 安装版

在 64 位 Windows 10 或 Windows 11 上运行 `AURIX-<版本>-x64-Setup.exe`。安装仅作用于当前用户。普通安装的完成页默认勾选「启动 AURIX」，点击「完成」即可打开程序，也可以稍后从开始菜单打开。按 `Alt+X` 可唤起面板。安装包包含截图文字识别所需的 Tesseract 和中英文模型，以及 Python 插件及其依赖，可离线安装和使用。

覆盖安装时，如果向导检测到 AURIX 正在运行，选择自动关闭应用程序即可继续。请先保存正在处理的内容。使用旧版安装包时，可先右键点击任务栏通知区域中的 AURIX 图标，选择「退出」。

## 快速开始

安装 GNU Make、Rust 和 Windows 链接工具后，在仓库根目录运行：

```powershell
make dev
```

Windows GNU 目标需要在 `PATH` 中提供 MinGW-w64 的 C 编译器和工具，例如 `gcc.exe`、`dlltool.exe` 和 `as.exe`。Windows MSVC 目标需要 Visual Studio C++ Build Tools 和 Windows SDK。SQLite 随程序编译。再次运行开发命令前，可用 `Ctrl+Q` 退出当前实例。

Windows x64 GNU 构建也支持用 LLVM-MinGW 编译 SQLite。`make dev` 和 `make package` 会查找 `%LOCALAPPDATA%\AURIX\toolchains\llvm-mingw` 下的工具。解压到其他位置时，可用 `LLVM_MINGW` 指定包含 `bin` 的目录。

- `Alt+X` 全局显示或收起三个窗口，`Esc` 收起，`Ctrl+Q` 退出。也可单击任务栏通知区域中的 AURIX 图标打开面板，或右键选择退出。图标可能位于 `^` 展开的隐藏图标区。
- 用 `↑` / `↓` 高亮结果，再用 `Enter` 执行，也可以直接点击结果。
- 输入 `vs` 或 `vscode` 搜索 Visual Studio Code，输入 `sz` 搜索设置，输入 `gj` 或 `cq` 搜索关机或重启。程序会在执行电源操作前再次确认。
- 将 `.lnk`、`.url` 或 `.exe` 拖入左侧应用栏，即可固定应用或快捷方式。
- 将文件或文件夹拖入右侧资源架，即可固定并直接打开。

## 开发版截图文字识别

安装 [Windows 版 Tesseract 5](https://tesseract-ocr.github.io/tessdoc/Installation.html)，将所需的 `.traineddata` 文件放在 `tesseract.exe` 同级的 `tessdata` 目录。安装 `chi_sim` 和 `eng` 后，识别默认同时使用简体中文和英文。AURIX 会检查 `PATH` 和常用安装目录。使用自定义目录时，可在运行 `make dev` 前设置并验证。

```powershell
$env:AURIX_TESSERACT_DIR = 'C:\Program Files\Tesseract-OCR'
& "$env:AURIX_TESSERACT_DIR\tesseract.exe" --list-langs
```

确认输出包含 `chi_sim` 和 `eng`。识别使用 `-l chi_sim+eng`，可处理同一选区内的中英文混排。[Tesseract 命令行用法](https://tesseract-ocr.github.io/tessdoc/Command-Line-Usage.html)

## 启用 Python 插件

安装 [uv](https://docs.astral.sh/uv/getting-started/installation/)，然后在当前检出的仓库根目录同步 Python 环境并启动开发版。uv 使用 Python 3.12 或以上版本，并按 `uv.lock` 把运行包和所有已声明的插件依赖装入当前目录的 `.venv`。

```powershell
make sync-plugins
make dev
```

在 Codex 中选择 `AURIX` 本地环境创建工作树时，设置脚本会自动执行 `make sync-plugins`。也可以在任何已有的检出目录中运行这个命令，同步新增或更新的插件依赖。

Codex 创建本地托管工作树时，会按根目录的 `.worktreeinclude` 将项目已有的 `.env` 复制到新工作树。直接运行 `git worktree add` 时需自行复制。

在命令面板输入 `1+2`，命令列表直接显示 `3`，点击或按回车可复制结果。输入原文后选择「翻译」，中文默认译成英文，其他受支持语言默认译成中文。也可以用 `AURIX_PYTHON` 指定 Python 解释器的绝对路径。

## 构建 Windows 安装包

在 x64 Windows 上准备上文的 Rust 构建工具、uv，以及 [Inno Setup 6.3 或以上版本](https://jrsoftware.org/inno-setup/downloads)。打包时由 uv 运行构建脚本，构建脚本会联网下载随安装包分发的嵌入式 Python。

按开发版说明准备可随产品分发的 x64 Tesseract 5 运行时。打包脚本会复制引擎、同目录 DLL、两个模型和运行时自带的许可材料，验证打包后的引擎能独立列出语言。安装版从安装目录的 `ocr` 子目录加载它们，用户无需另装 Tesseract 或配置 `PATH`。

```powershell
make package
```

安装包输出到 `%LOCALAPPDATA%\AURIX\packages\AURIX-<版本>-x64-Setup.exe`，版本号取自 `Cargo.toml`。成品文件继承用户目录的 Windows 完整性级别，避免在低完整性工作区打包时导致安装器无法写入用户的临时目录。打包默认使用 `PATH` 中的 uv，可用 `make package UV="C:/path/to/uv.exe"` 指定其位置。若 Inno Setup 装在自定义目录，可将环境变量 `ISCC` 设为 `ISCC.exe` 的完整路径。

打包默认从随包分发的 Tesseract EXE 和 DLL 副本中移除调试信息。请将 MinGW-w64 Binutils 的 GNU `strip.exe` 加入打包环境的 `PATH`，或将环境变量 `AURIX_OCR_STRIP` 设为它的完整路径。需要保留 OCR 调试信息时，运行 `make package KEEP_OCR_DEBUG=1`。

项目根目录有 `.env` 时，打包会将其原样放入安装包。包含真实密钥的安装包仅供自用。参阅[插件环境变量](docs/plugins.md#插件环境变量)。

## 项目文档

- [窗口与操作](docs/windows.md)
- [目录结构与运行数据](docs/project-structure.md)
- [内置工具与插件开发](docs/plugins.md)
