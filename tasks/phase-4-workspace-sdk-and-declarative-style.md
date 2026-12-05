# 阶段 4：工程化拆分 Cargo Workspace 与增强声明式协议

- **状态**：已实现，桌面验收完成
- **前置依赖**：[阶段 3](phase-3-migrate-translation-and-previews.md)
- **关联计划**：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md#阶段-4工程化拆分-workspace-与设计系统为后续插件铺路)

## 任务目标

将插件接口、样式组件库和内置混合插件 UI 抽离为清晰的 Cargo Workspace 结构，同时升级纯 Python 声明式 UI 协议的布局与样式能力，并同步完善开发文档与模板。

## 涉及文件

- `Cargo.toml`
- `crates/aurix-plugin-sdk/`（新建）
- `crates/aurix-plugin-translation/`（新建）
- `src/plugins/panel.rs`
- `src/ui/palette/plugin_panel.rs`
- `src/ui/widgets.rs`
- `docs/plugins.md`
- `docs/plugin-development.md`
- `examples/`

## 实施清单

- [x] **建立 Cargo Workspace 与 `aurix-plugin-sdk`**
  - [x] 将根 `Cargo.toml` 升级为 Workspace，新建 `crates/aurix-plugin-sdk`。
  - [x] 将 `PluginUi`、`PluginBackend`、`HostContext`、`UiDirective`、公共协议类型及主题色板/通用 UI 组件（卡片、Pill 下拉、代码块、状态栏）迁入 `aurix-plugin-sdk`。
  - [x] 将 `TranslationUi` 迁入独立 crate `crates/aurix-plugin-translation` 作为官方混合插件样板。
- [x] **增强声明式 UI 协议**（`src/plugins/panel.rs`、`src/ui/palette/plugin_panel.rs`）
  - [x] 新增容器节点：`Row`、`Column`、`Card`、`ScrollArea`（支持 `gap`、`padding`、`weight`）。
  - [x] 新增语义化样式令牌：`tone`（`default` / `accent` / `muted` / `success` / `warning` / `danger`）、`size`、`monospace`。
  - [x] 为 `Input` / `Select` 增加可选 `onChange` 实时通知（支持 `debounceMs`），让纯 Python 插件也能实现实时过滤或正则预览。
- [x] **完善文档与最小插件模板**
  - [x] 更新 `docs/plugins.md` 与 `docs/plugin-development.md`，说明 `schemaVersion: 2` 清单、Rust UI + Python 逻辑插件结构及扩展声明式控件规范。
  - [x] 在 `examples/` 提供可运行的混合插件示例与增强声明式插件示例。

## 验收标准

- [x] `cargo test --workspace` 全量通过。
- [x] `make package` 在隔离验证目录中生成 Windows 安装包。
- [x] `make dev` 启动后完成桌面交互冒烟。
- [x] 按新文档模板可独立新增一个混合插件而不改动 `Palette` 核心调度代码。
