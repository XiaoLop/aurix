# 阶段 2：抽象 `PluginUi` Trait、`HostContext` 与 `UiRegistry`

- **状态**：`[x] 已实现`
- **前置依赖**：[阶段 1](phase-1-backend-rpc.md)
- **关联计划**：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md#阶段-2抽象-pluginui-traithostcontext-与-uiregistry)

## 任务目标

建立统一的前端插件生命周期接口（`PluginUi`）与宿主能力边界（`HostContext`、`UiDirective`），让命令面板与独立窗口管理器不再直接绑定 `PluginPanel`，同时兼容 `schemaVersion: 1` 与新清单格式。

## 涉及文件

- `src/plugins.rs`
- `src/ui/palette/commands.rs`
- `src/ui/palette/plugin_panel.rs`
- `src/ui/palette.rs`
- `src/plugins/tests.rs`

## 实施清单

- [x] **定义前端核心接口与宿主上下文**
  - [x] 定义 `PanelMode`（`Embedded` / `Detached`）、`LaunchContext`（初始 `query`、附件列表、前台窗口上下文）。
  - [x] 定义 `HostContext`（提供 `backend` 句柄、剪贴板读写、窗口上下文、打开外部 URL 等受控能力）。
  - [x] 定义 `UiDirective`（`None`、`Detach`、`ClosePanel`、`ClosePalette`、`CopyAndClose(String)` 等）。
  - [x] 定义 `PluginUi` trait：`on_open`、`on_input_changed`、`draw`、`desired_height`、`window_size`、`on_close`。
- [x] **引入 `UiRegistry` 并升级清单解析**（`src/plugins.rs`）
  - [x] 在 `Manifest` 中支持可选 `frontend`（`native_rust` / `declarative` / `none`）和 `backend`（`python` / `rust` / `none`）字段；`schemaVersion: 1` 自动按 `declarative + python` 解析。
  - [x] 实现 `UiRegistry`，按 `uiId` 注册 `PluginUi` 工厂函数，并在加载清单时校验 `native_rust` 引用的 `uiId` 是否已注册。
- [x] **改造 `Commands` 容器**（`src/ui/palette/commands.rs`）
  - [x] 将 `embedded` 与 `detached` 持有类型从写死的 `PluginPanel` 替换为封装 `Box<dyn PluginUi>` 的会话结构体（保留 `panel_id` 与多实例独立窗口支持）。
  - [x] `Commands::draw_task`、`show_windows`、`task_height` 统一通过 `PluginUi` trait 驱动并处理 `UiDirective`。
- [x] **迁移 `PluginPanel` 为默认声明式实现**（`src/ui/palette/plugin_panel.rs`）
  - [x] 将 `PluginPanel` 重构/封装为实现 `PluginUi` 的 `DeclarativePanelUi`。
  - [x] 保留嵌入式面板高度自适应与「在新窗口打开」后状态/在途任务无缝延续的行为。
- [x] **补充测试**
  - [x] 在 `src/plugins/tests.rs` 增加 `schemaVersion: 2` 与旧版清单兼容解析、缺失 `uiId` 诊断报错测试。
  - [x] 验证 `Commands` 对虚拟 `PluginUi` 实现的打开、分离、关闭与 `Drop` 取消行为。

## 验收标准

- [x] `cargo test` 全量通过。
- [x] 原有声明式面板（如 `examples/panel-demo`）的打开、表单编辑、动作提交、新窗口分离与取消任务全部正常。
