# AURIX 插件架构演进任务索引

对应总体计划：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md)

| 阶段 | 任务文档 | 状态 | 前置依赖 | 核心目标 |
| --- | --- | --- | --- | --- |
| 阶段 1 | [phase-1-backend-rpc.md](phase-1-backend-rpc.md) | `[ ] 待开始` | 无 | 泛化后端 JSON-RPC 协议并抽出 `PluginBackend` 抽象 |
| 阶段 2 | [phase-2-plugin-ui-trait.md](phase-2-plugin-ui-trait.md) | `[ ] 待开始` | 阶段 1 | 抽象 `PluginUi` trait、`HostContext` 与 `UiRegistry`，改造面板容器 |
| 阶段 3 | [phase-3-migrate-translation-and-previews.md](phase-3-migrate-translation-and-previews.md) | `[ ] 待开始` | 阶段 2 | 迁移翻译插件和颜色预览特判，跑通混合插件闭环 |
| 阶段 4 | [phase-4-workspace-sdk-and-declarative-style.md](phase-4-workspace-sdk-and-declarative-style.md) | `[ ] 待开始` | 阶段 3 | 拆分 Cargo Workspace SDK 与增强声明式布局样式协议 |

## 全局回归命令

```powershell
cargo test
.venv\Scripts\python.exe -m unittest discover -s python/tests
```
