# 1.2 多显示器工作区与 DPI 适配

来源见 [原路线图 1.2 多显示器与异构 DPI 适配](../plans/roadmap-and-optimizations.md#12-多显示器与异构-dpi-适配)。

## 目标

面板应在用户当前操作的显示器展开，并按该显示器的工作区和 DPI 排布三个窗口。

## 实施范围

- 将 `src/platform.rs` 中基于 `SPI_GETWORKAREA` 和 `GetDpiForSystem()` 的查询改为按目标显示器获取信息。原计划允许按鼠标位置或前台窗口定位，副屏光标场景是明确验收要求。
- 使用 `MonitorFromPoint` 或 `MonitorFromWindow` 定位显示器，通过 `GetMonitorInfoW` 读取 `rcWork`，并读取该屏 DPI（原计划给出 `GetDpiForMonitor`）。
- 每次 `change_visibility(true, ...)` 刷新目标显示器，并用 `Layout::for_area` 重算布局。

## 验收标准

- [ ] 在两个 DPI 不同的显示器之间移动光标，分别按 `Alt+X`，命令面板、Dock 和资源架均落在光标所在屏幕并正确对齐、缩放。
- [ ] 有任务栏占用工作区时，三窗口仍按目标屏幕的可用区域定位。
