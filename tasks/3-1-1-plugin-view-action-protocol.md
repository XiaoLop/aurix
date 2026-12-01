# 3.1.1 插件 View 与 Action 消息协议

来源见 [原路线图 3.1 落地通用声明式插件面板协议](../plans/roadmap-and-optimizations.md#31-落地通用声明式插件面板协议)。

## 目标

为插件输出声明式界面和接收用户动作定义消息。设计依据见 [插件开发设想](../docs/plugin-development.md)。

## 依赖与关联

依赖 [2.1.1 Python 常驻 Worker 与生命周期管理](2-1-1-python-workers.md)。

## 实施范围

- 扩展 `src/plugins/python.rs` 和 `python/xl_tools_runtime/protocol.py`，在 `Progress`、`Result`、`Error` 基础上增加 `View` 和 `Action`。
- 明确插件如何发送视图、宿主如何回传用户动作，以及消息如何与请求关联。

## 验收标准

- [ ] 示例插件能够输出视图并接收到宿主回传的动作。
- [ ] 现有进度、结果和错误消息仍能正确处理。
