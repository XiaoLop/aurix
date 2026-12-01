# AURIX 任务清单

根据 [AURIX 功能演进与优化计划](../plans/roadmap-and-optimizations.md) 整理。任务编号沿用原章节，末位编号用于区分同一章节下可单独验收的子任务。

## Phase 1 基础稳定性与性能快赢（短期）

- [ ] [1.1 单实例保护与重复唤起](1-1-single-instance.md)
- [ ] [1.2 多显示器工作区与 DPI 适配](1-2-per-monitor-layout.md)
- [ ] [1.3.1 静置面板降频渲染](1-3-1-adaptive-repaint.md)
- [ ] [1.3.2 资源架路径状态异步缓存](1-3-2-shelf-path-cache.md)
- [ ] [1.3.3 附件与截图缩略图异步生成](1-3-3-async-thumbnails.md)
- [ ] [1.4.1 命令面板候选列表滚动与计数](1-4-1-palette-result-navigation.md)
- [ ] [1.4.2 补全应用图标加载请求](1-4-2-app-icon-queue.md)
- [ ] [1.4.3 应用索引刷新节流](1-4-3-app-index-refresh.md)
- [ ] [1.4.4 统一面板文案与清理原型文件](1-4-4-palette-copy-and-cleanup.md)

## Phase 2 核心架构升级与配置中心（中期）

- [ ] [2.1.1 Python 常驻 Worker 与生命周期管理](2-1-1-python-workers.md)
- [ ] [2.1.2 插件清单运行期热重载](2-1-2-plugin-hot-reload.md)
- [ ] [2.2.1 设置持久化与设置中心入口](2-2-1-settings-center.md)
- [ ] [2.2.2 自定义唤起与截图快捷键](2-2-2-configurable-hotkeys.md)
- [ ] [2.2.3 外观、模块开关与开机自启](2-2-3-appearance-and-startup.md)
- [ ] [2.2.4 插件诊断与密钥配置界面](2-2-4-plugin-settings-and-keys.md)
- [ ] [2.3.1 搜索排序与别名范围确认](2-3-1-search-usage-ranking.md)
- [ ] [2.3.2 命令面板多附件交互](2-3-2-multiple-attachments.md)

## Phase 3 插件界面协议与效率工具生态（中长期）

- [ ] [3.1.1 插件 View 与 Action 消息协议](3-1-1-plugin-view-action-protocol.md)
- [ ] [3.1.2 声明式插件面板渲染与窗口切换](3-1-2-plugin-panel-rendering.md)
- [ ] [3.1.3 翻译面板接入统一交互](3-1-3-translation-panel-alignment.md)
- [ ] [3.2.1 剪贴板历史搜索与回贴](3-2-1-clipboard-history.md)
- [ ] [3.2.2 响应式转换插件与快速搜索模板](3-2-2-responsive-utilities.md)
- [ ] [3.2.3 窗口切换与上下文附件](3-2-3-window-context.md)
- [ ] [3.3.1 截图选区微调、标注与动作栏](3-3-1-capture-region-tools.md)
- [ ] [3.3.2 悬浮贴图操作与识别入口](3-3-2-pin-window-controls.md)
- [ ] [3.3.3 OCR 文本整理、编辑与多语种](3-3-3-ocr-result-editing.md)
