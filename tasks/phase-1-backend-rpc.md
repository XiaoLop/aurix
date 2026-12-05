# 阶段 1：泛化后端 RPC 协议与 `PluginBackend` 抽象

- **状态**：`[x] 已实现`
- **前置依赖**：无
- **关联计划**：[rust-ui-python-logic-plugin-architecture.md](../plans/rust-ui-python-logic-plugin-architecture.md#阶段-1泛化后端-rpc-协议与-pluginbackend-抽象)

## 任务目标

在不破坏现有 `invoke` / `action` 协议及所有内置插件的前提下，为 Rust 与 Python Worker 之间新增通用的异步 JSON-RPC 通道（支持结构化 JSON 返回与流式事件），并抽出 `PluginBackend` 抽象供后续 Rust UI 插件调用。

## 涉及文件

- `src/plugins/python.rs`
- `src/plugins.rs`
- `src/plugins/python/tests.rs`
- `python/xl_tools_runtime/protocol.py`
- `python/xl_tools_runtime/__main__.py`
- `python/tests/`

## 实施清单

- [x] **扩展 Rust 侧请求/响应协议**（`src/plugins/python.rs`）
  - [x] 在 `RequestKind` 中新增 `Rpc { method: String, params: serde_json::Value }`。
  - [x] 在响应 `Message` 中新增 `RpcResult { data: serde_json::Value }` 与 `Stream { chunk: serde_json::Value }`。
  - [x] 新增对应的 `RpcTask` / `RpcEvent`（`Progress`、`Stream`、`Success(Value)`、`Error`、`Cancelled`），保持原有 `Task` / `TaskEvent` 向后兼容。
- [x] **扩展 Python 运行时协议**（`python/xl_tools_runtime/protocol.py`、`__main__.py`）
  - [x] `read_request` 支持 `type: "rpc"`，校验 `method`（合法标识符）与 `params`。
  - [x] `Reporter` 新增 `stream(chunk)` 与 `rpc_result(data)`（沿用 `MAX_RESPONSE_BYTES` 限制与 UTF-8 JSON 行编码）。
  - [x] 运行时入口支持插件导出通用方法路由（例如 `@method("name")` 装饰器或 `METHODS` 映射），同时兼容旧版 `run` / `run_panel` / `on_action`。
- [x] **抽象 `PluginBackend` 句柄**（`src/plugins.rs`）
  - [x] 定义轻量非阻塞的 `PluginBackend` 接口 / 句柄，暴露 `call(method, params, ctx) -> Result<RpcTask, String>`。
  - [x] 确保 `RpcTask` 在 `Drop` 时自动触发取消标志，防止关闭 UI 后残留无用计算。
- [x] **补充测试**
  - [x] 在 `src/plugins/python/tests.rs` 新增：RPC 正常往返、流式多帧推送、任务中途取消、Python 抛 `PluginError` 传递。
  - [x] 在 `python/tests/` 新增运行时 `rpc` 请求校验与路由分发单元测试。

## 验收标准

- [x] `cargo test` 全量通过，无编译警告新增。
- [x] Python 单元测试全量通过。
- [x] 现有 `calculator`、`utilities`、`translation` 插件功能无任何回归。
