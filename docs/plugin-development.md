# 插件交互说明

本文说明 AURIX 命令的触发方式，以及插件功能面板如何在宿主中呈现。当前可用的清单、Python 接口和声明式面板协议见[本地命令插件](plugins.md)。

## 命令面板术语

| 术语 | 定义 |
| --- | --- |
| **命令列表** | 命令面板下方的列表。 |
| **命令** | 命令列表中的每一项。 |
| **响应式命令** | 根据用户当前输入直接得出结果，并在命令列表的对应项中显示。例如输入 `1+2` 时，命令直接显示 `3`。 |
| **嵌入式功能面板** | 调用命令后，在命令面板内展示结果或提供后续操作的界面。 |
| **外嵌功能面板** | 调用命令后，弹出的独立功能窗口。 |
| **无结果命令** | 调用后直接完成操作，无需展示结果。例如打开应用或执行后台自动化操作。 |

## 命令触发与结果呈现

命令的触发方式和结果的呈现位置各自独立。响应式命令在输入变化时更新列表项，用户按回车后的行为可以另行定义，例如复制当前结果。主动调用命令时，可以打开功能面板，也可以直接执行操作。普通命令返回空字符串表示成功完成，宿主清空输入并收起命令面板。返回非空文本时保留结果，复制成功后再清空并收起。执行失败时保留输入并显示错误。打开应用所出现的目标应用窗口属于操作本身，因此打开应用仍是无结果命令。

嵌入式面板用 `UiDirective::CopyAndClose` 提交最终结果。宿主确认剪贴板写入成功后才关闭面板、清空输入并收起窗口。写入失败时保留面板供重试。转为独立窗口时，宿主在会话交接后清空命令框。详见[命令交互流程](command-input-flow.md)。

同一个命令可以先在嵌入式功能面板中显示预览，再通过「在新窗口打开」进入外嵌功能面板。切换时沿用当前的表单值、结果和正在运行的任务，用户可以接着操作。

宿主按内容特征、命令名或关键词筛选候选。插件收到正文 `input` 和参数对象 `params`，按命令 ID 分派操作。输入或附件变化后，宿主丢弃属于旧输入的结果。计算器和转换工具使用响应式命令更新候选，回车复制结果。宿主为同一个插件复用常驻 Python Worker。

开发目录关联后，还要在「配置与权限」中允许执行并确认所需权限。第三方响应式命令由用户选中后才预览。Python 按当前用户权限运行，无系统沙箱。匹配规则和 Python 协议 v2 的迁移方式见[本地命令插件](plugins.md#当前清单与迁移)。

## 插件如何开发功能面板

新增面板先阅读 [UI 开发规范](ui-design.md)。声明式插件用语义样式表达层级，原生面板复用 SDK 主题；不要复制预览稿中的颜色或自行绘制通用表单。

**Python 插件声明界面和操作，AURIX 用 egui 渲染并管理窗口**。插件可以提供文本、图片预览、输入框、下拉框和按钮等控件的配置，也可以处理用户触发的动作。宿主负责布局、主题、键盘焦点和面板状态。

1. 用户调用命令，插件返回控件配置、初始数据和可用动作。
2. 宿主创建面板实例，保存当前表单值和执行结果。
3. 用户点击按钮，宿主将面板启动时的正文、参数和附件，连同动作 ID 和当前字段值一起交给 Python。
4. Python 返回进度和结果，宿主更新发起该动作的面板实例。耗时操作可以沿用现有的进度和取消机制。

面板状态由宿主保存，Python Worker 按插件复用。现有插件返回的字符串仍显示为只读文本结果，保留滚动和复制能力。

| 面板 | 如何承载 | 适合的交互 |
| --- | --- | --- |
| **嵌入式功能面板** | 复用命令面板内的结果区域，由宿主管理面板高度、滚动和焦点。 | 短结果、小表单、基本预览和少量操作。 |
| **外嵌功能面板** | 使用 eframe 创建独立窗口，复用同一套控件和动作接口。插件可提供标题和建议尺寸，窗口可以在命令面板收起后继续使用。 | 长文本、大图预览和需要持续操作的多步流程。 |

自定义交互可以通过 Rust 实现 `PluginUi`。独立窗口使用「返回命令面板」时，宿主将同一面板实例移回空闲的嵌入位置。

### Rust UI 与 Python 后端

1. 在 Rust crate 中依赖 `aurix-plugin-sdk`，实现 `PluginUi` 并导出返回 `Box<dyn PluginUi>` 的工厂函数。
2. 在 Python 的 `main.py` 中通过 `METHODS` 声明服务方法。方法接收 `(params, reporter)` 并返回 JSON 值。用 `reporter.progress(text)` 报告进度，`reporter.stream(chunk)` 发送中间 JSON 块，`PluginError` 返回可展示的错误。
3. 在 `plugin.json` 中用 `frontend.uiId` 绑定工厂，并用 `backend.entry` 指向 Python 文件。
4. 给宿主添加 crate 路径依赖，在 `UiRegistry::built_in()` 中注册工厂，并将插件清单和 Python 入口放入 `plugins/<id>/`。

`PluginUi::on_open` 通过 `LaunchContext.input` 接收正文字符串，`LaunchContext.params` 接收 `serde_json::Value` 对象。没有正文时输入为空字符串，未指定参数时为 `{}`。从旧版 SDK 迁移时将 `launch.query` 替换为 `launch.input`，删除对命令前缀的解析。面板可在 `preferred_panel_mode` 中按正文选择布局。例如翻译命令只选工具时打开空白独立窗口，收到短原文时嵌入命令面板。

通过 `host.backend.call(method, params, host.ctx.clone())` 取得 `RpcTask`。用 `try_recv` 或 `try_iter` 读取事件。宿主收到事件后会请求当前视口重绘。持有活跃任务的 UI 应在 `PluginUi::set_viewport` 中调用 `task.set_viewport(viewport)`。任务离开作用域时自动取消，插件用 `UiDirective` 请求窗口切换、复制或关闭。

运行[原生回显示例](../examples/native-echo/)时，在根应用添加 `aurix-native-echo = { path = "examples/native-echo" }`，注册 `registry.register("example.echo", aurix_native_echo::create)`，并将示例的 `plugin.json` 和 `main.py` 放到 `plugins/native-echo/`。链接新 crate 后用 `cargo check` 更新锁文件，再运行 `make dev`，输入「原生回显」打开面板。

### 根据输入选择面板模式

原生 Rust 面板使用默认的 `embedded_or_detached` 模式时，可以实现 `PluginUi::on_panel_mode_request`，无需新增清单字段。固定为 `embedded` 或 `detached` 的面板保持原有模式。Python 声明式面板和 WebView 不提供这个 Rust 回调。

例如，[翻译插件](../crates/aurix-plugin-translation/src/lib.rs)遇到多行原文或超过 100 个字符的原文时请求独立窗口。引入 `aurix_plugin_sdk::{PanelMode, PanelModeContext}` 后，在 `impl PluginUi` 中添加以下方法。

```rust
fn on_panel_mode_request(&self, ctx: &PanelModeContext<'_>) -> Option<PanelMode> {
    let text = ctx.source_text();
    if text.contains(['\r', '\n']) || text.chars().nth(100).is_some() {
        return Some(PanelMode::Detached);
    }
    None
}
```

`ctx.command_id` 是插件内的命令 ID，`ctx.query` 是命令输入，`ctx.attachments` 是附件列表。用户可能用「翻译」筛选文本附件，此时原文在附件中。`ctx.source_text()` 优先取第一个文本附件，没有文本附件时取 `query`，保留换行和空格。

| 调用时机 | `ctx.trigger`（`PanelTrigger`） | `ctx.current_mode` | 返回 `None` 的行为 |
| --- | --- | --- | --- |
| 首次提交命令，`on_open` 之后 | `Submit` | `None` | 使用 `preferred_panel_mode()`，默认嵌入 |
| 嵌入期间输入或附件变化，`on_input_changed` 之后 | `InputChanged`、`Paste` 或 `AttachmentChanged` | `Some(PanelMode::Embedded)` | 保持嵌入 |

首次粘贴后再选择命令，触发原因是 `Submit`。面板已打开时，宿主在输入法提交后判断实际变化，同一帧只回调一次。附件变化优先于文本粘贴，恢复原文或仅重绘界面不会触发回调。若编辑器已设置 `dismiss_on_attachment`，添加附件仍会关闭当前编辑器。

返回 `Some(PanelMode::Embedded)` 或 `Some(PanelMode::Detached)` 可明确选择模式。回调只判断展示方式，业务请求仍由插件原有逻辑发起。宿主切换窗口时复用会话和任务，不重复调用 `on_open`。独立窗口内的编辑不会触发自动返回。支持 `UiDirective::Reattach` 的面板手动返回后，恢复原文不会立即再次弹窗。

### 声明式布局与实时更新

在「插件与密钥」关联[实时筛选示例](../examples/live-form/)的绝对目录后输入「实时筛选示例」。新版容器可直接放在原有的 `controls` 数组中。

| 属性 | 行为 |
| --- | --- |
| `row`、`column`、`card`、`scrollArea` | 通过 `children` 嵌套节点。 `gap` 控制子节点间距，`padding` 控制内边距。 `row` 下的直接子容器可用 `weight` 分配宽度，默认权重为 1。 |
| `tone`、`size`、`monospace` | 可从容器继承。 `tone` 提供 `default`、`accent`、`muted`、`success`、`warning` 和 `danger`。 `size` 提供 `small`、`normal` 和 `large`。 |
| `onChange` | 用于 `input` 和 `select`。使用 `{"actionId":"filter","debounceMs":250}`，省略延迟时采用 250 ms，支持 0–5000 ms。 |

字段变化后，宿主按字段防抖，并用既有的 `on_action` 向 Python 发送当前表单。按钮动作优先处理。界面在等待自动响应时仍可编辑，宿主会保留这些新编辑。每个视图最多 64 个节点，所有节点 ID 在当前视图内唯一。

## 本地验证

用带表单的插件验证功能面板。在嵌入式功能面板提交表单并查看进度，再通过「在新窗口打开」确认表单值、任务和结果可以继续使用。计算器验证响应式命令，应用启动验证无结果命令。

## 生成插件与发布归档

参阅[创建、调试和打包 Python 插件](plugin-packaging.md)，选择命令或表单模板。发布时通过顶层 `resources` 显式加入本地模块和资源目录。

## 翻译能力接口

宿主通过 `text.translate@1` 获取译文。新提供者只需清单和 Python 入口，无需注册 Rust 界面。把下面的声明放入 `plugin.json` 顶层。`command` 必须引用本插件的已有命令。`method` 对应 Python 的 `METHODS` 字典键。当前每个插件最多声明一个此版本的能力。

```json
{
  "capabilities": [
    {"id":"text.translate", "version":1, "command":"preview", "method":"local_echo"}
  ]
}
```

| 项目 | 约定 |
| --- | --- |
| 输入 | `source` 是非空原文，保留换行和空格。`sourceLanguage` 当前为 `auto`。`targetLanguage` 支持 `auto`、`zh`、`en`、`ja`、`ko` |
| 正常返回 | 返回含非空字符串 `translation` 的 JSON 对象。截图译文只采用最终结果 |
| 进度与流 | `reporter.progress(message)` 报告文字，`reporter.stream(chunk)` 发布 JSON 中间值。两者都不能替代最终返回值 |
| 错误 | 抛出 `xl_tools_runtime.protocol.PluginError` 给出可公开的提示。未导出方法、超时、无效译文均显示失败，不切换其他插件 |
| 取消 | 宿主取消排队或在途请求，丢弃迟到结果。运行中的 Python 进程可能被终止，不能依赖清理回调。已发出的网络请求无法撤回 |

截图宿主按选择和权限调用导出方法，不运行命令搜索。内置翻译保留原有 `configured_services` 和 `translate`，由适配器处理服务选择。新提供者无需实现服务列表。当前没有开放插件间调用。

### 离线验证示例

1. 关联 [local-translate](../examples/local-translate/)，在「配置与权限」中允许运行，设置输出前缀并保存。用 `local` 找到工具并输入 `hello`。普通命令使用 `run`，截图翻译使用 `METHODS["local_echo"]`。两个入口读取同一个 `get_setting("prefix")`。
2. 将模拟耗时设为 5 秒，选为截图提供者。打开译文页后，在等待期间改动识别文字并重新查看译文，确认只显示最终原文对应的结果。禁用该插件，确认仍能复制原文。测试结束后可重新选回内置翻译。
3. 关联 [live-form](../examples/live-form/)，开启「默认区分大小写」并授权。输入「实时筛选示例」，用 `APPLE` 筛选，切换大小写选项并重置。`run_panel` 和 `on_action` 通过 `reporter.view` 更新控件，重置沿用插件设置。
4. 其他示例包括 [普通响应式命令](../examples/uppercase/) 和 [面板按钮动作](../examples/panel-demo/)。

### 内置资源维护

[内置资源列表](../plugins/bundled.json) 指定保留 ID 与可选默认快捷工具。宿主、Windows 安装资源暂存和面板基准共用此表。新增内置插件时检查目录名、清单 ID、默认快捷入口和运行时依赖。开发目录不加入此表。
