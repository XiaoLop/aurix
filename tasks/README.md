# AURIX 插件架构演进任务索引

对应总体计划：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md)

| 阶段 | 任务文档 | 状态 | 前置依赖 | 核心目标 |
| --- | --- | --- | --- | --- |
| 阶段 1 | [phase-1-backend-rpc.md](phase-1-backend-rpc.md) | `[x] 已实现` | 无 | 泛化后端 JSON-RPC 协议并抽出 `PluginBackend` 抽象 |
| 阶段 2 | [phase-2-plugin-ui-trait.md](phase-2-plugin-ui-trait.md) | `[x] 已实现` | 阶段 1 | 抽象 `PluginUi` trait、`HostContext` 与 `UiRegistry`，改造面板容器 |
| 阶段 3 | [phase-3-migrate-translation-and-previews.md](phase-3-migrate-translation-and-previews.md) | `[x] 已实现，桌面验收完成` | 阶段 2 | 迁移翻译插件和颜色预览特判，跑通混合插件闭环 |
| 阶段 4 | [phase-4-workspace-sdk-and-declarative-style.md](phase-4-workspace-sdk-and-declarative-style.md) | `[x] 已实现，桌面验收完成` | 阶段 3 | 拆分 Cargo Workspace SDK 与增强声明式布局样式协议 |

## 全局回归命令

```powershell
cargo test --workspace
.venv\Scripts\python.exe -m unittest discover -s python/tests
```

## 验证记录

Rust 工作区和 Python 单元测试已通过。插件、命令面板和截图翻译的集成测试使用实际 Worker，翻译服务使用合成响应。原生回显示例在临时副本中完成静态注册并通过编译。

`make package` 已在隔离验证目录生成 Windows 安装包。开发版从普通用户目录启动时已验证托盘注册成功。阶段 3 和阶段 4 的桌面验收已由用户确认完成。
