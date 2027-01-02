# <img src="assets/logo.png" width="48" height="48" align="center" alt=""> AURIX

AURIX 是用 Rust 和 egui/eframe 编写的 Windows 桌面工具。中间的命令面板用于搜索应用和文件、打开系统入口和执行本地插件。左侧 Dock 栏用于固定、启动和切换应用，右侧功能面板提供快捷工具和常用资料。程序也提供区域截图、悬浮贴图和本地 OCR。

## 持续集成

[GitHub Actions CI](.github/workflows/ci.yml) 在分支推送和拉取请求时运行，也支持手动触发和其他工作流调用。CI 使用 Windows Server 2022、Rust stable MSVC x64 和 Python 3.12，缓存 Cargo 与 uv 依赖。标签推送不会直接触发此工作流。

本地可在项目根目录用 PowerShell 复现检查。

```powershell
$env:UV_PYTHON = '3.12'
$env:PYTHONUTF8 = '1'
uv sync --locked --all-extras
.venv\Scripts\python.exe -m unittest discover -s python/tests
uv run scripts/test_plugin_cli.py
uv run --no-project --with jsonschema==4.26.0 scripts/check_plugin_schema.py
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked
cargo build --workspace --locked
cargo test --workspace --locked
```

现有 Rust 格式差异清理前，格式检查只报告差异。Clippy 使用项目默认的 lint 级别。编译、测试、清单校验或 Clippy 报错都会导致 CI 失败。

## GitHub 发布

[Release 工作流](.github/workflows/release.yml) 支持手动试打包和推送版本标签发布。首次使用前参阅[发布配置与验签说明](docs/release.md)。

## 安装版

在 64 位 Windows 10 或 Windows 11 上运行 `AURIX-<版本>-x64-Setup.exe`。安装仅作用于当前用户。普通安装的完成页默认勾选「启动 AURIX」，点击「完成」即可打开程序，也可以稍后从开始菜单打开。按 `Alt+X` 可唤起面板。安装包包含截图文字识别所需的 Tesseract 和中英文模型，以及 Python 插件及其依赖，可离线安装和使用。

覆盖安装时，如果向导检测到 AURIX 正在运行，选择自动关闭应用程序即可继续。请先保存正在处理的内容。使用旧版安装包时，可先右键点击任务栏通知区域中的 AURIX 图标，选择「退出」。

## 屏幕画笔

按 `Alt+Shift+D` 或点击右侧快捷工具里的「屏幕画笔」，在鼠标所在的显示器上标注。可以在设置中改键。已自定义工具布局的用户可在快捷工具设置中手动添加画笔。

- 拖动工具栏顶部的短横条移动工具栏。选择画笔、直线、箭头、矩形或椭圆，再选择颜色和粗细。
- 按住 `Shift` 拖动可画正方形、正圆，或将直线和箭头的角度约束到 45° 的倍数。
- 再按同一快捷键或点击「鼠标」即可操作下方应用。标注固定在屏幕上，不随页面滚动。再按快捷键恢复绘制。
- 绘制模式下单击鼠标右键即可退出画笔并清除本次标注。鼠标穿透时，右键仍由下方应用处理。
- 画笔窗口获得焦点时，按 `Ctrl+Z` 撤销、`Ctrl+Y` 重做。清空也可以撤销。按 `Esc` 或点击「退出画笔」结束本次标注，退出后不保留图形。

## 快速开始

安装 GNU Make、Rust 和 Windows 链接工具后，在仓库根目录运行：

```powershell
make dev
```

`make dev` 复用已有构建产物，按需编译并启动。需要强制重新编译主程序时，运行 `make rebuild`。它只清理 `aurix` 包的开发构建产物，保留依赖缓存，然后重新编译并启动。

Windows GNU 目标需要在 `PATH` 中提供 MinGW-w64 的 C 编译器和工具，例如 `gcc.exe`、`dlltool.exe` 和 `as.exe`。Windows MSVC 目标需要 Visual Studio C++ Build Tools 和 Windows SDK。SQLite 随程序编译。再次运行开发命令前，可用 `Ctrl+Q` 退出当前实例。

Windows x64 GNU 构建也支持用 LLVM-MinGW 编译 SQLite。`make dev`、`make rebuild` 和 `make package` 会查找 `%LOCALAPPDATA%\AURIX\toolchains\llvm-mingw` 下的工具。解压到其他位置时，可用 `LLVM_MINGW` 指定包含 `bin` 的目录。

- `Alt+X` 全局显示或收起三个窗口。`Esc` 从二级选择返回，普通搜索时收起面板。`Ctrl+Q` 退出。也可单击任务栏通知区域中的 AURIX 图标打开面板，或右键选择退出。图标可能位于 `^` 展开的隐藏图标区。
- 用 `↑` / `↓` 高亮结果，再用 `Enter` 执行，也可以直接点击结果。
- 输入 `vs` 或 `vscode` 搜索 Visual Studio Code，输入 `sz` 搜索设置，输入 `gj` 或 `cq` 搜索关机或重启。程序会在执行电源操作前再次确认。
- 将 `.lnk`、`.url` 或 `.exe` 拖入左侧 Dock 栏，即可固定应用或快捷方式。
- 将文件或文件夹拖入右侧功能面板，即可固定并直接打开。

## 智能搜索

在命令面板直接输入 `1000`，可查看米转英里、十进制转十六进制等候选，选择「更多换算」可更改方向。输入 `1700000000`、`#ff0000`、`{"a":1}` 或 `100+200`，面板会优先推荐时间戳转换、颜色转换、JSON 格式化或计算器。也可以先用工具名或关键词筛选，再输入正文。

[候选分五档排序](docs/command-input-flow.md#候选排序与学习)。插件只按输入特征学习同档偏好，权重随时间衰减。多次选择生成二维码也不会让它越过强特征工具。插件学习记录不保存正文。应用搜索继续按关键词学习，反复用同一短词成功打开某个应用会提高它的排名。可在「设置中心 → 数据与诊断」单独重置应用或清空应用搜索学习。

## 面板交互

- 复制文本后 3 秒内按 `Alt+X`，空白命令面板会回填原文。直接输入或用 `Ctrl+V` 粘贴也能匹配工具。上下键选择，回车执行。翻译、二维码和网页搜索等通用操作最多显示两条，其余在「更多操作」中。
- 功能面板有八个工具位置。点击 ＋ 或右键工具进入「设置中心 → 快捷工具」，可搜索、添加、移除、拖动排序或恢复默认。所有工具独立启动，保留命令面板草稿与附件。快捷截图直接复制，翻译和二维码打开空白编辑窗口。
- 在设置的「外观与启动」中展开「文件搜索」，选择桌面、下载、文档、固定文件夹和固定文件，或输入绝对路径添加目录。默认递归搜索，支持文件名、扩展名、中文和拼音。只缓存名称、路径、类型与匹配信息，缓存文件为数据目录下的 `file-index-v1.json`。关闭文件搜索可清除缓存。
- 文件结果按 Enter 打开，Ctrl+Enter 定位，Ctrl+C 复制路径（选中文字时优先复制选区）。右键选择其他操作。
- 两侧栏不弹出悬停文字简介。右键功能面板中的文件或文件夹可查看路径和管理固定项，点击菜单外或按 `Esc` 关闭菜单。
- Dock 栏左键激活或启动应用，中键请求新实例。运行中的可匹配窗口显示圆点，唤起前的活动应用显示短条。首次悬停约 300 毫秒，在图标右侧预览左键将切换到的窗口。连续切换图标时，预览等待缩短到约 80 毫秒。移开鼠标或拖动时收起。最小化窗口可能只显示最后一帧。

| 从哪里拖动 | 放到哪里 | 结果 |
| --- | --- | --- |
| 命令面板的应用 | Dock 栏 | 卡片出现图钉和「松开固定到 Dock」时，松开即可固定 |
| 桌面或资源管理器中的应用和快捷方式 | Dock 栏 | 使用 Windows 提供的拖动图像，固定后原文件留在原处 |
| 命令面板的文件或文件夹 | 功能面板 | 按类型固定 |
| 功能面板中的文件 | Dock 栏应用图标 | 将文件传给该应用，不更改系统关联 |
| 功能面板中的文件 | 命令面板 | 打开、定位、复制路径、复制文件或调用兼容插件 |
| 声明了 quickTool 的插件命令 | 快捷工具格 | 优先使用空位，重复拖入高亮已有位置 |

拖动中可按 Esc 取消。文件操作模式按 Esc 恢复之前的搜索文本。应用能否打开具体文件取决于自身的命令行支持。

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

在命令面板输入 `1+2`，命令列表直接显示 `3`，点击或按回车可复制结果。输入原文后选择「翻译」，中文默认译成英文，其他受支持语言默认译成中文。截图翻译可以在「插件与密钥」里[选择提供者](docs/plugins.md#截图翻译提供者)。也可以用 `AURIX_PYTHON` 指定 Python 解释器的绝对路径。

## 开发插件包

在仓库根目录执行 `.\aurix-plugin.cmd create hello-world` 创建 Python 插件，执行 `.\aurix-plugin.cmd dev hello-world --trust --input hello` 调试。使用 `.\aurix-plugin.cmd pack hello-world` 生成 `hello-world/dist/hello-world-0.1.0.aurix`。开发时可直接关联源码目录。分发时，在「设置 → 插件」选择「导入插件…」，核对来源和权限后确认。只安装可信包，Python 代码以当前用户身份运行。详见[开发工具与插件包规范](docs/plugin-packaging.md)。

旧插件需迁移到 [Python 协议 v2](docs/plugins.md#view-和-action-协议)。普通命令签名为 `run(command_id, attachments, input, params, progress)`，正文与参数分开传递。用 `match.features` 声明支持的内容特征，用 `match.fallback` 标记通用操作。

## 构建 Windows 安装包

在 x64 Windows 上准备上文的 Rust 构建工具、uv，以及 [Inno Setup 6.3 或以上版本](https://jrsoftware.org/inno-setup/downloads)。打包时由 uv 运行构建脚本，构建脚本会联网下载随安装包分发的嵌入式 Python。

按开发版说明准备可随产品分发的 x64 Tesseract 5 运行时。打包脚本会复制引擎、同目录 DLL、两个模型和运行时自带的许可材料，验证打包后的引擎能独立列出语言。安装版从安装目录的 `ocr` 子目录加载它们，用户无需另装 Tesseract 或配置 `PATH`。

```powershell
make package
```

安装包输出到 `%LOCALAPPDATA%\AURIX\packages\AURIX-<版本>-x64-Setup.exe`，版本号取自 `Cargo.toml`。成品文件继承用户目录的 Windows 完整性级别，避免在低完整性工作区打包时导致安装器无法写入用户的临时目录。打包默认使用 `PATH` 中的 uv，可用 `make package UV="C:/path/to/uv.exe"` 指定其位置。若 Inno Setup 装在自定义目录，可将环境变量 `ISCC` 设为 `ISCC.exe` 的完整路径。

打包默认从随包分发的 Tesseract EXE 和 DLL 副本中移除调试信息。请将 MinGW-w64 Binutils 的 GNU `strip.exe` 加入打包环境的 `PATH`，或将环境变量 `AURIX_OCR_STRIP` 设为它的完整路径。需要保留 OCR 调试信息时，运行 `make package KEEP_OCR_DEBUG=1`。

打包时排除项目 `.env` 和插件数据。请在目标机器的「插件与密钥」中配置翻译服务。参阅[插件环境变量](docs/plugins.md#插件环境变量)。

## 项目文档

- [UI 开发规范 · Graphite Mint](docs/ui-design.md) — 修改原生窗口、设置、插件或 WebView 前先读。
- [窗口与操作](docs/windows.md)
- [目录结构与运行数据](docs/project-structure.md)
- [内置工具与插件开发](docs/plugins.md)
