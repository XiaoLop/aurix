# 阶段 3：迁移现有特例，跑通“Rust UI + Python 逻辑”闭环

- **状态**：已实现，桌面验收完成
- **前置依赖**：[阶段 2](phase-2-plugin-ui-trait.md)
- **关联计划**：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md#阶段-3迁移现有特例跑通rust-ui--python-逻辑闭环)

## 任务目标

彻底移除宿主代码中针对具体插件的硬编码分支（`translation` 与 `is_color_preview`），将翻译插件迁移为标准“Rust UI + Python 逻辑”混合插件，完成全链路闭环验证。

## 涉及文件

- `src/ui/palette/translation.rs`
- `src/ui/palette.rs`
- `src/ui/palette/responsive.rs`
- `src/plugins.rs`
- `plugins/translation/plugin.json`
- `plugins/translation/main.py`

## 实施清单

- [x] **改造 `plugins/translation/main.py` 与清单**
  - [x] 在 `plugins/translation/main.py` 中使用阶段 1 新增的通用 RPC 方法暴露 `translate`（接收原文、目标语言、服务名，返回结构化译文/语种数据），并兼容旧路径直至测试迁移完成。
  - [x] 更新 `plugins/translation/plugin.json`，声明 `frontend: { kind: "native_rust", uiId: "aurix.translation" }` 与 `backend: { runtime: "python", entry: "main.py" }`。
- [x] **将 `Translation` 迁移为 `PluginUi` 实现**（`src/ui/palette/translation.rs`）
  - [x] 实现 `PluginUi` trait，将 500ms 输入防抖、语种/服务下拉状态、状态提示、复制译文与快捷回车逻辑封装在 `TranslationUi` 内部。
  - [x] 改用 `HostContext::backend.call("translate", ...)` 发起翻译，不再模拟构造 `PanelAction` 表单字段。
  - [x] 在宿主启动时将 `"aurix.translation"` 注册到 `UiRegistry`。
- [x] **清理 `Palette` 与 `CommandId` 硬编码**
  - [x] 从 `src/ui/palette.rs` 删除 `translation: Translation` 字段及所有 `self.translation.*` / `id.is_translation()` 特判逻辑。
  - [x] 从 `src/plugins.rs` 删除 `CommandId::is_translation()`。
- [x] **泛化响应式候选行预览样式**（`src/ui/palette/responsive.rs`、`src/plugins.rs`）
  - [x] 移除 `CommandId::is_color_preview()` 特判，改为由清单命令元信息或结构化预览类型驱动列表项色块渲染。
- [x] **更新并扩展测试**
  - [x] 更新 `src/ui/palette.rs` 中与翻译交互相关的单测（验证通过通用 `Commands` / `PluginUi` 路径触发）。
  - [x] 验证翻译面板支持分离为独立窗口并保留当前原文与译文。

## 验收标准

- [x] `src/ui/palette.rs` 与 `src/plugins.rs` 中不再出现任何特定插件 ID 的硬编码判断。
- [x] `cargo test` 与 `python/tests/test_translation.py` 全部通过。
- [x] 通过 `make dev` 实测翻译插件：输入防抖、语种切换、服务切换、错误提示、复制及分离独立窗口均正常。
