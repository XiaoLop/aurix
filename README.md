# XL Tools

一个用 Rust 和 egui/eframe 编写的灵动岛风格 Windows 桌面交互 Demo。主显示器上包含三个无边框黑曜石胶囊窗口：

- **顶部中央灵动岛**：支持胶囊态到搜索面板的弹性展开与收起动效，内置拟人化眨眼徽标与动态频谱。
- **左侧贴边岛**：从桌面或资源管理器拖入 `.lnk`、`.url` 和 `.exe` 固定常用应用。点击启动，拖动排序，右键可重命名、修改路径、打开所在位置或取消固定。
- **右侧贴边岛**：紧贴屏幕右边缘，显示时从屏幕外向内平滑滑入，展示动态状态卡片、快捷空间与快捷文件。

## 运行

安装 GNU Make、Rust 和对应的 Windows 链接工具后，在项目目录运行：

```powershell
make dev
```

`make dev` 每次都会重新编译 XL Tools，再启动程序。Cargo 会复用已编译的依赖。再次运行命令前，可用 `Ctrl+Q` 退出当前实例。

Windows GNU 目标需要在 `PATH` 中提供 MinGW-w64 工具，例如 `dlltool.exe` 和 `as.exe`。Windows MSVC 目标需要 Visual Studio C++ Build Tools 和 Windows SDK。

## 操作

| 操作 | 效果 |
| --- | --- |
| 启动 Demo | 三个灵动岛窗口分别从屏幕外平滑展开，焦点进入搜索框 |
| `Alt+X` | 即使当前在其他应用中，也能同时显示或收起三个窗口 |
| `Esc` | 收起三个窗口，进程继续运行 |
| `↑` / `↓` 和 `Enter` | 移动高亮，打开匹配的固定应用或选中示例结果 |
| 点击左侧应用 | 通过 Windows Shell 启动应用 |
| 点击右侧空间或文件 | 将该条目填入顶部灵动岛搜索框 |
| `Ctrl+Q` | 退出程序，释放快捷键 |

关闭 Windows「动画效果」时会自动跳过过渡动画直接切换。如果系统已经把 `Alt+X` 分配给其他应用，启动时会显示占用提示。

点击 Microsoft Edge 图标或执行对应搜索结果时，XL Tools 会先切换到现有 Edge 窗口。找不到窗口时才会启动 Edge。

拖动左侧图标时，可以将它放到栏底出现的 × 区域取消固定。通过 `make dev` 启动时，应用列表和顺序保存在项目的 `.xl-tools/apps.json`。直接运行时默认使用 `%LOCALAPPDATA%\XL Tools\apps.json`，可通过 `XL_TOOLS_DATA_DIR` 指定其他可写目录。
