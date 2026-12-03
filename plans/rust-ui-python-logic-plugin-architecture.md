# AURIX 插件架构演进计划（Rust UI + Python 逻辑）

> 创建时间：2026-12-03  
> 适用仓库：`xl-tools`（AURIX）

---

## 一、背景与现状问题

目前 AURIX 已经具备基础的 Python 插件子进程池与声明式面板能力，但在“Rust 负责 UI 样式、Python 负责业务逻辑”的混合扩展模式上，存在以下架构瓶颈：

1. **定制 UI 与命令面板强耦合**
   - [src/ui/palette/translation.rs](src/ui/palette/translation.rs) 实质上已经是“Rust 写 UI + Python 跑逻辑”的混合形态，但它直接作为字段硬编码在 [src/ui/palette.rs](src/ui/palette.rs) 的 `Palette` 结构体中（通过 [src/plugins.rs](src/plugins.rs) 中的 `CommandId::is_translation()` 分支触发）。
   - [src/ui/palette/responsive.rs](src/ui/palette/responsive.rs) 中存在 `CommandId::is_color_preview()` 特判，用于给颜色插件渲染色块预览。
2. **通用协议表达力有限**
   - [src/plugins/panel.rs](src/plugins/panel.rs) 的 `View` 仅支持扁平的 5 种控件（`Text`、`Code`、`Input`、`Select`、`Image`），缺少容器排版、主题语义样式以及实时输入变更事件。
3. **后端通信与面板协议绑定过紧**
   - [src/plugins/python.rs](src/plugins/python.rs) 的 `RequestKind` 与 [python/xl_tools_runtime/protocol.py](python/xl_tools_runtime/protocol.py) 目前仅定义了 `Invoke` 和 `Action { action: PanelAction }`，Rust UI 无法以通用 RPC 方式主动调用 Python 服务方法或接收结构化 JSON / 流式输出。

---

## 二、目标架构总览

### 1. 核心分层：前后端正交分离

将插件拆分为**前端 UI（Frontend）**与**后端逻辑（Backend）**两个正交维度：

- **Frontend（UI 与交互层，Rust）**：负责 60fps 渲染、布局、主题样式、动画、防抖、快捷键及独立窗口（Embedded ⇄ Detached）切换。
  - **轨道 A（Native Rust UI）**：通过独立 Rust 模块或 Workspace crate 实现 `PluginUi` trait，自由使用 `egui` 编写定制界面。
  - **轨道 B（Declarative UI）**：宿主内置通用渲染器（也实现 `PluginUi`），将纯 Python 插件发来的布局/样式 Schema 统一绘制为 AURIX 视觉风格，支持外部插件免编译热插拔。
- **Backend（逻辑与数据层，Python / Rust）**：通过统一的 `PluginBackend` 非阻塞异步 RPC 通道提供业务能力；Python 侧由现有的 `WorkerPool`（`--worker` 常驻进程 + Windows Job Object 托管）执行。

### 2. 两条解耦的生命周期

| 维度 | 管理主体 | 创建时机 | 销毁时机 | 特性 |
| --- | --- | --- | --- | --- |
| **UI 会话生命周期（`PluginUi`）** | `Commands` / 独立视口管理器 | 用户激活命令时调用 `on_open()` | 关闭面板或独立窗口时调用 `on_close()` 并 `Drop`（自动取消在途 `RpcTask`） | 短命、可多实例并发（支持分离为独立窗口） |
| **后端进程生命周期（`WorkerPool`）** | `plugins::Registry` | 首次收到 `backend.call()` 时懒启动 | 空闲满 5 分钟（`IDLE_TIMEOUT`）、超时（`TIMEOUT`）/崩溃、点击热重载、或主程序退出（Job Object 清理） | 长寿、跨会话复用内存缓存与连接池 |

### 3. 清单演进方向（兼容 `schemaVersion: 1`）

```json
{
  "schemaVersion": 2,
  "id": "translation",
  "commands": [],
  "frontend": {
    "kind": "native_rust",
    "uiId": "aurix.translation",
    "mode": "embedded_or_detached"
  },
  "backend": {
    "runtime": "python",
    "entry": "main.py"
  }
}
```

- 旧版 `schemaVersion: 1` 清单无需改动，解析时默认映射为 `frontend: declarative` + `backend: python`。

---

## 三、分阶段实施计划

### 阶段 1：泛化后端 RPC 协议与 `PluginBackend` 抽象
**目标**：在不破坏现有 `invoke` / `action` 插件与测试的前提下，打通“Rust UI 主动调 Python 服务函数”的异步通道。

- **主要改动文件**：
  - [src/plugins/python.rs](src/plugins/python.rs)
  - [src/plugins.rs](src/plugins.rs)
  - [python/xl_tools_runtime/protocol.py](python/xl_tools_runtime/protocol.py)
  - [python/xl_tools_runtime/__main__.py](python/xl_tools_runtime/__main__.py)
- **具体任务**：
  1. 在 `RequestKind` 中新增 `Rpc { method: String, params: serde_json::Value }`；在响应 `Message` 中新增通用 `RpcResult { data: serde_json::Value }` 与 `Stream { chunk: serde_json::Value }`（保留原有 `Progress`、`View`、`Result`、`Error`）。
  2. Python 运行时提供 `@method("name")` / 路由分发机制，使 `main.py` 既能写原有 `run` / `run_panel`，也能暴露多个服务方法。
  3. 在 `src/plugins.rs` 抽出轻量的 `PluginBackend` 句柄（封装 `call(method, params, ctx) -> Result<RpcTask, String>`），屏蔽底层子进程管理细节。
- **验收标准**：
  - `src/plugins/python/tests.rs` 新增 RPC 调用、流式进度、请求取消、错误返回单测并全部通过。
  - 现有 `calculator`、`utilities`、`translation` 及 `python/tests/test_translation.py` 全量测试通过。

---

### 阶段 2：抽象 `PluginUi` Trait、`HostContext` 与 `UiRegistry`
**目标**：统一插件面板容器，消除 `Commands` 对 `PluginPanel` 唯一实现的绑定。

- **核心接口草案**：
  ```rust
  pub trait PluginUi: Send {
      fn on_open(&mut self, launch: LaunchContext, host: &mut HostContext);
      fn on_input_changed(&mut self, query: &str, attachments: &[Attachment], host: &mut HostContext) {}
      fn draw(&mut self, ui: &mut egui::Ui, mode: PanelMode, host: &mut HostContext) -> UiDirective;
      fn desired_height(&self) -> f32 { 330.0 }
      fn window_size(&self) -> egui::Vec2 { egui::vec2(560.0, 480.0) }
      fn on_close(&mut self, _host: &mut HostContext) {}
  }
  ```
- **主要改动文件**：
  - [src/plugins.rs](src/plugins.rs)（支持 `schemaVersion: 2` 清单解析、`UiRegistry` 绑定校验）
  - [src/ui/palette/commands.rs](src/ui/palette/commands.rs)（将 `embedded` / `detached` 持有类型抽象为包含 `Box<dyn PluginUi>` 的会话对象）
  - [src/ui/palette/plugin_panel.rs](src/ui/palette/plugin_panel.rs)（重构为 `DeclarativePanelUi`，作为 `PluginUi` 的默认实现）
- **具体任务**：
  1. 设计 `HostContext`（提供 `backend` 句柄、剪贴板读写、窗口上下文、复制/粘贴、关闭面板或分离窗口指令）与 `UiDirective`（`None`、`Detach`、`ClosePanel`、`ClosePalette`、`CopyAndClose(String)`）。
  2. 在 `UiRegistry` 中按 `uiId` 注册 Rust UI 工厂函数。
  3. 保持 `DeclarativePanelUi` 对嵌入式面板和独立 `Viewport` 窗口切换的现有行为完全一致。
- **验收标准**：
  - 所有现有声明式插件（包括 `examples/panel-demo`）行为与原本完全一致。
  - 支持在“命令面板内嵌入”与“独立窗口分离”之间无缝切换并保留状态。

---

### 阶段 3：迁移现有特例，验证“Rust UI + Python 逻辑”闭环
**目标**：消除宿主代码中针对具体插件的硬编码分支，用真实业务验证新架构。

- **主要改动文件**：
  - [src/ui/palette/translation.rs](src/ui/palette/translation.rs)
  - [src/ui/palette.rs](src/ui/palette.rs)
  - [src/ui/palette/responsive.rs](src/ui/palette/responsive.rs)
  - [src/plugins.rs](src/plugins.rs)
  - [plugins/translation/plugin.json](plugins/translation/plugin.json) & [plugins/translation/main.py](plugins/translation/main.py)
- **具体任务**：
  1. 将 `Translation` 重构为实现 `PluginUi` 的标准混合插件（注册 ID：`aurix.translation`），通过 `PluginBackend::call("translate", ...)` 与 `plugins/translation/main.py` 通信。
  2. 从 `src/ui/palette.rs` 移除 `translation: Translation` 字段与相关特判分支；从 `src/plugins.rs` 移除 `CommandId::is_translation()`。
  3. 将 `responsive.rs` 中的 `id.is_color_preview()` 泛化为清单或结果元数据声明的渲染提示（如列表项预览类型 `color`），移除 `CommandId::is_color_preview()`。
- **验收标准**：
  - 翻译功能体验（500ms 防抖、语种/服务切换、回车复制、错误展示）保持一致，且额外支持作为普通 `PluginUi` 分离为独立窗口。
  - `src/ui/palette.rs` 不再包含任何特定插件的硬编码字段或分支。

---

### 阶段 4：工程化拆分 Cargo Workspace 与增强设计系统
**目标**：沉淀 SDK、UI 样式组件库与开发文档，降低后续新增混合插件与外部 Python 插件的成本。

- **主要改动**：
  - [Cargo.toml](Cargo.toml) 转为 Workspace，拆分 `crates/aurix-plugin-sdk`（`PluginUi`、`PluginBackend`、`HostContext`、协议定义与主题/通用样式控件）和独立插件 UI crate（如 `crates/aurix-plugin-translation`）。
  - 增强 [src/plugins/panel.rs](src/plugins/panel.rs) 声明式协议：补充布局容器（`Row`、`Column`、`Card`）、语义化样式令牌（`tone`、`size`、`monospace`）以及输入框 `on_change` 事件。
  - 更新 [docs/plugins.md](docs/plugins.md) 与 [docs/plugin-development.md](docs/plugin-development.md)，补充混合插件开发指南与最小模板。
- **验收标准**：
  - 新增一个混合插件（Rust UI crate + `plugins/<id>/main.py`）只需在 `UiRegistry` 注册一行工厂并放置插件目录，无需修改 `Palette` 与 `Launcher` 核心调度逻辑。
  - `make dev`、`cargo test`、`make package` 全流程通过。

---

## 四、关键约束与验证原则

1. **绝不在 UI 线程阻塞等待 Python**：所有后端调用均通过 `mpsc` 异步事件轮询驱动，保证主循环在动画/交互阶段稳定 60fps，后台待命态零空转（`repaint_delay = None`）。
2. **明确编译边界**：Rust UI 插件以 Workspace crate 形式静态链接并统一使用 `aurix-plugin-sdk`，避免跨动态库（DLL）传递不稳定 Rust ABI（如 `&mut egui::Ui`）。
3. **进程安全与资源清理**：所有 Python Worker 继续受 Windows Job Object（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`）托管，确保热重载或 `Ctrl+Q` 退出时无残留僵尸进程。
4. **每阶段必须回归验证**：每完成一个阶段均执行 `cargo test`、Python 单元测试及本地 `make dev` 手工冒烟检查，确认无回归后再推进下一阶段。
