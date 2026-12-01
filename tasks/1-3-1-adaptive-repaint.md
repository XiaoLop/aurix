# 1.3.1 静置面板降频渲染

来源见 [原路线图 1.3 降低空转功耗与消除 UI 线程阻塞](../plans/roadmap-and-optimizations.md#13-降低空转功耗与消除-ui-线程阻塞)。

## 目标

减少面板静置展开时的 GPU 读回和分层窗口更新。

## 实施范围

- 调整 `src/main.rs` 中面板可见时每 16 ms 请求重绘的逻辑。展开、收起和拖拽期间保持高帧率。
- 静置时将 Logo 浮动、Live 脉冲和频谱等微动画降至 15–20 FPS，或按原计划采用节能静态模式跳过空转重绘。
- 对照 `src/platform/layered_window.rs` 的 `LayeredWindow::paint`，验证重绘减少也降低了 `gl.read_pixels` 和 `UpdateLayeredWindowIndirect` 调用频次。

## 验收标准

- [ ] 用相同展开场景记录改动前后的 CPU、GPU 占用和重绘频次，确认静置开销明显下降。
- [ ] 展开、收起、拖拽和输入交互仍及时响应。
