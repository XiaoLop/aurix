# 2.1.1 Python 常驻 Worker 与生命周期管理

来源见 [原路线图 2.1 Python 插件常驻 Worker 与生命周期管理](../plans/roadmap-and-optimizations.md#21-python-插件常驻-worker-与生命周期管理)。

## 目标

复用 Python 进程，降低计算器等 `responsive` 插件连续触发时的冷启动开销。

## 实施范围

- 修改 `python/xl_tools_runtime/__main__.py` 和 `src/plugins/python.rs`，支持通过 stdin/stdout JSON Lines 在长连接中处理多次请求。
- 按插件 ID 复用 Worker，保留 `ProcessJob` 和 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`。支持单次请求超时、取消、崩溃后自动重启及空闲回收，原计划以 5 分钟为例。

## 验收标准

- [ ] 在计算器 120 ms 防抖的连续输入场景确认 Worker 进程复用，并对照冷启动路径记录响应延迟。
- [ ] 请求超时或取消后，后续请求仍返回自己的结果。
- [ ] 模拟进程崩溃可自动恢复，空闲达到回收阈值后进程被回收。
