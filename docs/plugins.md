# 本地命令插件

命令面板在本机识别输入内容，结合名称、关键词和附件筛选命令。直接输入数据即可查看候选，也可以先按名称选工具，再输入正文。应用搜索和 Windows 系统入口由 Rust 实现。Python 代码由本机子进程执行，原生界面由宿主注册。

命令触发与功能面板的设计说明见[插件交互说明](plugin-development.md)。

## 使用内置插件

Windows 安装版已包含 Python 运行时和内置插件。通过源码运行时，按[启用 Python 插件](../README.md#启用-python-插件)配置虚拟环境。

| 插件 | 输入条件 | 输出 |
| --- | --- | --- |
| [计算器](../plugins/calculator/plugin.json) | 无附件时输入公式，例如 `1+2` | 命令列表直接显示结果，点击或按回车可复制 |
| [翻译](../plugins/translation/plugin.json) | 输入原文后选择「翻译」，或搜索「翻译」打开空白编辑窗口 | 可指定语种及服务，自动模式下中文译成英文，其他受支持语言译成中文 |
| [二维码](../plugins/qrcode/plugin.json) | 输入文字或网址后选择「生成二维码」，也可添加文本附件 | 独立窗口生成二维码 |

计算器支持小数、括号、四则运算、乘方（`^` 或 `**`）和取余（`%`），也接受全角数字及常见的 `×`、`÷`、`−`。公式可用 `=` 开头。未完成的公式不显示结果，除以零等运算错误会在命令列表里提示。

### 配置翻译

| 服务 | 配置 |
| --- | --- |
| 火山引擎（默认） | 开通 `volc.speech.mt`，在 AURIX 设置与工具中心的「插件与密钥」页填写并保存 API Key。下一次翻译会读取新值，留空保存保留原值，点「清除此密钥」后保存才能清除。参阅[火山引擎机器翻译 API 文档](https://docs.volcengine.com/docs/doubao-voice/machine-translation-large-model-api-access-documentation?lang=zh)。 |
| Azure Translator | 在翻译插件的「配置与权限」中填写 Azure Translator Key，区域或多服务资源还需填写 Azure 区域。参阅 [Azure Translator v3 文档](https://learn.microsoft.com/azure/ai-services/translator/text-translation/reference/v3/translate)。 |

在命令面板输入原文，选中「翻译」并按回车。也可先搜索「翻译」打开空白独立窗口，再输入原文。可选自动、简体中文、英语、日语或韩语。更改语种或服务后，面板用当前原文重新翻译。编辑原文按 0.5 秒防抖。嵌入面板的译文就绪时，从原文输入框按回车或点「复制译文」可复制，成功后关闭嵌入面板、清空输入并收起命令面板。截图识别的译文页使用当前选定的提供者。

原文会发送至所选服务。火山引擎每条文本上限为 1024 Tokens。设置中心保存密钥后会刷新翻译 Worker。

### 截图翻译提供者

在「设置与工具中心 → 插件与密钥 → 截图翻译提供者」中选择插件。截图窗口正在显示译文时，切换会取消旧请求，并将当前识别文字发给新选择的插件。请先确认插件可信。识别文字页始终可以查看、编辑和复制原文。

- 未保存选择时，只有单个内置提供者才自动使用。出现多个声明时需要选择，即使其中一个已禁用。开发插件即使是唯一提供者也需要明确选择。
- 选择按插件 ID、来源、命令和方法保存。禁用、移除、撤销授权或入口改变后会提示重新选择。失败时不会尝试其他插件。重新启用原提供者后可继续使用。
- 这项选择只控制截图翻译。命令面板和已固定的快捷工具仍打开各自对应的插件。火山引擎与 Azure 是内置翻译插件内部的服务选项。

可关联 [本地模拟翻译](../examples/local-translate/) 验证接入。授权后使用 `local` 查找命令并输入 `hello`，默认结果为「本地 · hello」。再选择它作为截图翻译提供者。它只回显文字，便于离线验证协议。开发步骤见[翻译能力接口](plugin-development.md#翻译能力接口)。

### 插件环境变量

新插件通过 SDK 读取自己的配置。宿主清理继承环境，仅保留运行所需变量。旧代码依赖环境变量时，在清单字段声明 `env`，再由用户勾选对应映射并保存。映射只传递当前插件该字段的值。不要将真实凭据写进清单或示例。打包脚本排除项目 `.env`，并跳过插件目录里的 `.env`、`.env.*` 和 `plugin-data`。

**旧版翻译迁移**　打开「插件与密钥 → 翻译 → 配置与权限」，检查火山、Azure 和区域的状态，点击「确认迁移旧配置」。建议先迁移再编辑。直接保存新配置或恢复默认也会停止旧值回退，未迁移的值不会自动合并。旧文件保留，确认翻译正常后请自行处理其中的明文。

- 火山优先使用数据目录 `.env` 的 `AURIX_VOLCENGINE_API_KEY`，包括显式空值。缺失时依次查宿主环境、资源目录 `.env`，最后兼容 `XL_TOOLS_VOLCENGINE_API_KEY`。
- Azure 的 `AURIX_AZURE_TRANSLATOR_KEY`、`AURIX_AZURE_TRANSLATOR_REGION` 和旧火山变量依次查宿主环境、数据目录、资源目录。只有未迁移的翻译插件使用这条兼容路径。

### 配置与权限

以下片段可合并到 `plugin.json` 顶层。按实际需要声明权限。`key` 在插件内唯一，`label` 用于显示，`required` 控制必填，`default` 提供初始值。密钥禁止默认值。数值范围含两端，文本长度按字符计，多选值不能重复。

```json
{
  "permissions": ["network"],
  "settings": [
    {"key":"prefix","label":"前缀","type":"string","maxLength":32},
    {"key":"notes","label":"备注","type":"textarea"},
    {"key":"enabled","label":"启用缓存","type":"boolean","default":true},
    {"key":"limit","label":"条数","type":"number","min":1,"max":50,"default":5},
    {"key":"mode","label":"模式","type":"select","options":[{"label":"快","value":"fast"},{"label":"精细","value":"fine"}],"default":"fast"},
    {"key":"tags","label":"标签","type":"multiselect","options":[{"label":"常用","value":"common"}]},
    {"key":"token","label":"服务密钥","type":"secret","required":true,"env":"SERVICE_TOKEN"}
  ]
}
```

```python
from xl_tools_runtime import get_setting, get_settings

limit = get_setting("limit", 5)
settings = get_settings()  # 只读映射，多选返回元组
```

普通值、授权、兼容映射和凭据版本位于 `plugin-data/<id>/settings.json`。密钥由 Windows 凭据管理器保存。恢复默认需要确认，会删除此插件当前引用的密钥、映射及自定义授权。保存失败时旧引用保持有效。

权限包括 `network`、`clipboard.read`、`clipboard.write`、`files.read`、`files.write`、`storage`、`notification`、`window`，对应网络、剪贴板读写、文件读写、私有存储、通知和前台窗口上下文。声明权限不会自动增加 SDK 接口。内置插件初始授予声明权限。开发目录需额外确认执行。缺少任一声明权限会阻止调用和预览。授权按来源和插件 ID 记录，同一目录后续的代码编辑沿用授权。**Python 无沙箱**，插件仍能直接调用系统接口。

## 桌面 Toast

在 `plugin.json` 顶层的 `permissions` 数组中加入 `"notification"`，并在插件设置中确认授权。宿主在鼠标所在屏幕的工作区底部显示短提示，沿用主程序的动效与省电设置。截图期间和 Python 自动预览期间不显示插件提示。同一帧有多条提示时保留最后一条。

三种 SDK 都提供 `success`、`info`、`warning`、`error` 和 `color`。标题必填，最多 80 个字符。可选详情最多 160 个字符，两者都使用单行纯文本。颜色值可用 `#6EE7B7` 或 `rgb(110, 231, 183)`。成功、信息和颜色提示停留约 1.7 秒，警告和错误约 2.6 秒。

| 插件入口 | 调用示例 |
| --- | --- |
| Rust 原生面板 | `host.toast().success("已保存");` |
| Rust 原生面板附带详情 | `host.toast().show(aurix_plugin_sdk::ToastKind::Info, "导出完成", Some("3 个文件".into()));` |
| Rust 后端的 `TaskSender` | `tx.toast().warning("仅保存了部分结果");` |
| Python 普通命令 `run` 的末尾参数 | `progress.toast.success("已保存", detail="报告.pdf")`，原有 `progress("正在保存")` 仍可使用 |
| Python 面板、动作及 RPC 的末尾参数 | `reporter.toast.color("已复制颜色", "#6EE7B7")` |
| WebView 页面 | `aurix.toast.error("导出失败", "请检查目录权限");` |

Rust 用 `host.toast().enabled()` 或 `tx.toast().enabled()` 查询可用性，Python 和 WebView 分别用 `reporter.toast.enabled` 和 `aurix.toast.enabled`。发送方法返回布尔值，表示是否已提交请求。提示不会改变任务结果或关闭面板。仅在操作发生时发送，避免放在逐帧绘制代码里。支持旧宿主时可用 `getattr(reporter, "toast", None)` 或 `aurix.toast?.success("已保存")` 检测接口。

## 添加插件

开发工具支持创建、静态校验、直接调试和生成可复验归档。资源白名单和发布规则见[插件打包指南](plugin-packaging.md)。

1. 在独立目录中放入 `plugin.json` 和 Python 入口。可直接使用 [大写转换示例](../examples/uppercase/)。开发目录无需打包，避免同时把同一插件复制进内置目录。
2. 打开设置与工具中心的「插件与密钥」，在「开发目录」输入包含清单的目录绝对路径。检查代码后勾选信任并关联。插件和后续修改的代码都能以当前用户权限执行，能直接访问系统文件。请勿关联不可信或他人可写的目录。
3. 在「配置与权限」中确认可信来源、授予所需权限并保存。搜索 `upper` 并选择「转为大写」，输入 `hello`，确认显示 `HELLO`。保存对入口、导入模块或资源的编辑后，等待约一秒再试。解除关联会保留源文件。
4. 第三方依赖通过 backend.requirements 和包内 Wheel 独立安装。详见[离线依赖与调试](plugin-packaging.md#离线依赖与调试)。开发宿主先运行 make sync-plugins 准备校验工具。

## 插件重载与 Worker 刷新

在「插件与密钥」按名称、目录、命令或关键词搜索。筛选已启用、已禁用、异常或待配置的插件。翻译插件缺少火山和 Azure 密钥时显示待配置，仍可进入界面。展开命令详情可查看来源路径、命令 ID、关键词与最近日志。

| 操作 | 结果 |
| --- | --- |
| 启用或禁用 | 按插件 ID 保存到本地设置数据库，写入失败保留原状态。禁用会取消任务、关闭相关窗口并撤下候选。已固定的快捷工具保留位置并显示不可用 |
| 重启 | 撤销该插件的旧会话，下一次调用再启动 Worker。其他插件继续运行 |
| 重新扫描 | 启动、托盘重载和设置页扫描共用后台线程。内置根目录无法读取时保留上一次列表，单项失败则撤下命令并展示原因。修复后点击「重试」 |
| 开发目录自动重载 | 每 500 ms 比较一次内容指纹，连续两次稳定后刷新。忽略 `dist`、`.git`、`.venv`、`__pycache__`、`.pytest_cache`、`*.pyc`、`.env` 和 `plugin-data`。请仅关联插件自身目录 |
| 保存翻译密钥 | 原子替换成功后刷新翻译 Worker。修改旧环境文件后重新扫描只影响尚未迁移的翻译插件 |
| 进程异常退出 | 一分钟内连续三次异常退出会暂停该插件，修复后点「重试」。普通业务报错不计入崩溃次数 |

同一 Python 插件串行执行，最多排队 16 项。显式调用优先，同一命令的待处理预览只保留最新一项。超时从入队计时。Rust 后端使用两个执行线程，最多排队 16 项，处理器应定期检查取消标志。超过 60 秒将丢弃迟到的 Rust 结果。

全局扫描诊断写入数据目录的 `plugins.log`。Python 错误及标准错误输出写入 `plugin-data/<id>/logs/runtime.log`，各日志保留当前文件和两份历史文件，每份最大 2 MiB。宿主对已知的受管密钥原文进行遮盖。插件不得自行输出敏感内容。

开发版从构建时的仓库路径读取 `plugins/`，默认使用仓库中的 `.venv\Scripts\python.exe`。安装版从程序目录读取 `plugins\`，默认使用随附的 `python\python.exe`。两种版本都可用 `AURIX_PYTHON` 指定其他解释器的绝对路径。指定的解释器需包含运行包和所需依赖。本地插件代码以当前用户权限执行。

### 当前清单与迁移

以[大写转换](../examples/uppercase/)为例，关联 `examples/uppercase/` 的绝对目录并授权。用 `upper` 或「大写」找到工具，选中后输入 `hello` 即可预览并复制 `HELLO`。

```json
{
  "id": "uppercase",
  "name": "转为大写",
  "version": "1.0.0",
  "backend": { "runtime": "python", "entry": "main.py" },
  "commands": [{
    "id": "convert",
    "title": "转为大写",
    "trigger": "responsive",
    "keywords": ["upper", "大写"],
    "match": {
      "features": ["english"],
      "attachments": { "max": 0 }
    }
  }]
}
```

- 旧清单删除 `schemaVersion` 和 `priority`，补齐 `name` 与 SemVer `version`。原顶层 `runtime`、`entry` 移入 `backend`。返回视图的 Python 插件指定 `frontend.kind` 为 `declarative`。保留插件和命令 ID 可继续使用原快捷键。
- `description`、`author`、`category`、`icon`、HTTPS `homepage`、SemVer `minAppVersion` 可选。命令可有自己的 `icon`。图标可以使用 `builtin:languages`、`builtin:qr`、`builtin:terminal`、`builtin:code`。命令优先使用自己的图标，缺省继承插件图标。包内图标路径仍校验相对路径和链接，目前显示通用图标。命令可用 `shortTitle` 设置快捷工具和网址附件候选的短标题。
- [JSON Schema](plugin.schema.json)用于编辑器结构检查。安装开发依赖 `jsonschema` 后执行 `python scripts/check_plugin_schema.py`。文件存在性、原生工厂、版本兼容、命令引用、正则语义等由宿主最终校验。
- 发现记录区分内置、已安装和开发目录。启动时加载内置插件、已校验的用户安装版本与已关联的开发目录。可[安装、更新和回退本地包](plugin-packaging.md#安装与版本管理)。[WebView 独立窗口](plugin-webview.md)支持纯页面和 Python 后端。未知字段会导致该插件加载失败。

插件 ID 在注册表中唯一，长度为 1–64 个字符，使用小写 ASCII 字母、数字、连字符和下划线，以字母或数字开头。不能使用 Windows 设备名（`con`、`prn`、`aux`、`nul`、`com1` 至 `com9`、`lpt1` 至 `lpt9`）。命令 ID 在插件内唯一，可使用大小写 ASCII 字母、数字、连字符和下划线。`entry` 指向插件目录内的 Python 文件。

原生界面的 `quickTool` 指向同一插件中可独立打开的命令。目标命令要将 `quickTool` 设为自己的 ID，使用 `invoke` 触发方式，允许无附件启动，且窗口模式不能是 `embedded`。加载时若校验失败，该插件不会注册，诊断会指出对应的 `commands[i].quickTool`。

| 匹配字段 | 含义 |
| --- | --- |
| `attachments.min`、`attachments.max` | 附件个数下限和上限，默认下限为零，上限不限 |
| `attachments.kinds` | 清单识别 `file`、`image`、`text` 和 `window`。当前界面可添加文件和图片，宿主可提供窗口上下文 |
| `attachments.extensions` | 文件扩展名列表，包含前导点，匹配时忽略大小写 |
| `attachments.appIds` | 唤起面板前的前台应用必须匹配其中一项。支持可执行文件名、完整路径和 Windows 应用用户模型 ID（AUMID），忽略大小写 |
| `match.features` | 声明可处理的本地特征，例如 `["json"]`。完整标签见下文 |
| `match.fallback` | 布尔值。设为 `true` 表示内容匹配时作为通用操作，排在列表末尾 |
| `match.query` | 可选 Rust 正则字符串，按内容匹配。加载和重载时编译，支持子串、锚点、`(?i)` 忽略大小写 |
| `keywords` | 用于搜索和筛选的普通别名。命令和插件级别均可声明，命令级在前，去除空白并按忽略大小写去重 |

宿主在本地为每次输入选择一个类别，无需调用模型。`match.features` 中的任一项命中即可匹配。`text` 可以匹配任意非空内容，适用于配合 `"fallback": true` 声明通用操作。时间戳和普通数字属于不同类别，数字也不会因符合 JSON 标量语法而触发格式化。插件仍需校验执行时的输入和参数。

| 特征 | 输入示例 |
| --- | --- |
| `number`、`timestamp` | `1000`、`1700000000` |
| `expression`、`color` | `100+200`、`#ff0000` |
| `json`、`url` | `{"a":1}`、`https://example.org` |
| `unit_expression`、`base_expression` | `10 km to mi`、`ff 16 to 10` |
| `base64` | `aGVsbG8=` |
| `english`、`chinese`、`text` | `report`、`微信`、`?` |

迁移时，将命令别名放入 `keywords`，删除匹配和解析斜杠前缀的代码。优先使用 `match.features` 匹配内容，有特殊格式时再使用 `match.query`。省略 `match` 仍可通过插件名、命令标题、关键词、中文全拼或首字母搜索。附件数量、类型及授权限制继续生效。

宿主把插件、应用和文件一起排序，依次为置顶与精确命中、强特征、常规、弱特征、通用兜底。第三方插件自动匹配特征最高进入常规档，仅凭正则命中最高进入弱特征档，通用操作排在末尾。按名称精确查找和用户手动置顶可优先显示。点击偏好只在同档内生效。右键命令可置顶、取消置顶或清空插件命令历史，清空保留置顶和应用记录。详见[候选排序与学习](command-input-flow.md#候选排序与学习)。

声明 `window` 时，命令需要一个前台窗口上下文。宿主将它计入 `min` 和 `max`，并附在文件和图片附件之后。只声明 `appIds` 可筛选前台应用，例如 `{"appIds":["notepad.exe"],"max":0}`。需要在 Python 中读取窗口标题的命令可声明 `{"kinds":["window"],"appIds":["notepad.exe"],"min":1,"max":1}`。

命令的 `trigger` 默认为 `invoke`，选中后才执行。`responsive` 只适用于无面板 Python 后端。内置工具可按内容自动预览，第三方工具需用户明确选择后才预览。响应式命令应只读取输入并计算结果，编辑时可能反复执行。返回文本显示在命令列表中，`PluginError` 显示为错误提示。宿主丢弃过期预览，确认复制成功后清空输入并自动收起。

颜色类命令可以声明 `"preview": "color"`。当预览文本以 `#RRGGBB` 开头时，命令列表显示对应色块。

### 前后端组合

省略的前端或后端默认为 `none`，两者不能同时为空。

| 字段 | 取值和行为 |
| --- | --- |
| `frontend.kind` | `webview` 使用 ui/index.html，只支持 detached。`declarative` 接收 Python `view`。 `native_rust` 需要已静态注册的 `uiId`。 `none` 用于直接返回文本的 Python 命令。 |
| `frontend.style` | WebView 独立窗口共用无边框外壳。可选 `default`、`minimal`、`custom`，省略保留原有页面样式。参见[通用组件与关闭事件](plugin-window-ui.md)。 |
| `windows`、`commands[].window`、`commands[].route` | WebView 可用单 HTML 入口声明[多个窗口和内存路由](plugin-webview.md#多窗口和内存路由)，支持单实例复用和多实例。 |
| `frontend.mode` | 原生 UI 可使用 `embedded`、`detached` 或默认的 `embedded_or_detached`。双模式下可通过 [Rust SDK 回调根据输入选择面板模式](plugin-development.md#根据输入选择面板模式)。 |
| `frontend.width`、`height`、`resizable` | 原生独立窗口可指定正整数逻辑尺寸，受工作区限制。默认使用 UI 建议尺寸并允许缩放。 |
| `backend.timeout`、`idleTimeout` | Python 请求超时 1–300 秒，默认 60 秒。空闲回收 0–1800 秒，默认 300 秒，0 表示每次完成后回收。 |
| `backend.runtime` | `python` 需要插件目录内的 `entry`。原生 UI 可使用已注册的 `rust` 后端，或用 `none` 仅在本地绘制。 |

完整清单见 [翻译插件](../plugins/translation/plugin.json)和[实时筛选示例](../examples/live-form/plugin.json)。

## Python 入口

```python
def run(command_id, attachments, input, params, progress):
    return input.upper()
```

- `command_id` 是清单中选中的命令 ID。`input` 是正文字符串，启动时可为空。`params` 是命令参数字典，未指定参数时为 `{}`。无需从正文剥离命令名。
- `attachments` 是字典列表。文件和图片使用 `path` 保存绝对路径，剪贴板图片以临时 PNG 文件传入。文本附件使用 `text` 保存原文。
- 窗口附件使用 `kind: "window"`、`title` 和 `appId`。`appId` 优先使用 AUMID，其次使用可执行文件名。Windows 未提供标识时为 `null`。
- 调用 `progress("正在处理")` 更新状态，返回字符串作为结果。可从 `xl_tools_runtime.protocol` 导入 `PluginError`，抛出后面板会显示错误消息。

Rust 与 Python 桥接包通过 UTF-8 JSON 行传递请求、进度、结果和错误。插件的普通标准输出会重定向到标准错误。宿主按插件 ID 复用进程，同一插件的请求串行执行。插件入口在 Worker 启动后加载，模块变量可能跨请求保留，请在每次调用中重新初始化请求级状态。请求默认超时为 60 秒，单条协议消息的大小上限为 8 MiB。取消、超时或崩溃时宿主回收该进程，下次请求会启动新进程。默认空闲 5 分钟回收进程。

直接调用 `python -m xl_tools_runtime --entry ...` 时仍可通过 stdin 发送一条请求并关闭 stdin。宿主加 `--worker` 后可在同一连接上发送多条请求。

## View 和 Action 协议

Rust 与 Python Worker 使用协议 **v2**。普通调用和面板动作都传递唯一的 `requestId`、`commandId`、`input`、`params` 和 `attachments`。`input` 必须为字符串，`params` 必须为 JSON 对象。旧的 `query` 请求和旧版 Python 命令签名需要一起迁移。RPC 方法仍接收 `(params, reporter)`。

```json
{"version":2,"requestId":"demo-1","type":"invoke","commandId":"convert","input":"hello","params":{},"attachments":[]}
```

所有响应回显当前 `requestId`，进度和视图可在一条请求中发送多次，`result` 或 `error` 负责结束该请求。

插件可提供 `run_panel(command_id, attachments, input, params, reporter)` 接收普通调用。在其内部调用 `reporter.view({...})` 发出 `type: "view"` 响应的 `view` 对象，调用 `reporter.progress(message)` 更新进度。交互插件可以返回字符串或 `None`，后者发送空结果并完成请求。只提供 `run` 的插件返回结果字符串。

插件可提供 `on_action(command_id, attachments, input, params, action, reporter)` 处理动作。`input` 和 `params` 保留面板启动时的值。动作请求使用 `type: "action"` 和 `action` 对象，其中 `panelId` 标识当前面板实例，`actionId` 为按钮 ID，`fields` 为字段 ID 到当前字符串值的映射。每次动作都分配新的 `requestId`，同一个面板的 `panelId` 在首次调用后保持一致。插件可以根据动作发出新视图、进度和结果，也可抛出 `PluginError`。插件应使用传入字段保存表单状态，便于 Worker 重新启动后继续处理动作。

| 视图字段 | 内容 |
| --- | --- |
| `title`、`width`、`height` | 标题及可选的独立窗口建议尺寸，单位为逻辑像素 |
| `controls` | 最多 64 个按顺序显示的控件，每项包含唯一 `id` 和 `type` |
| `actions` | 最多 12 个按钮，每项包含唯一 `id` 和 `label` |
| `text` 控件 | `spans` 数组，每项有 `text` 和可选的 `strong`、`italic` |
| `code` 控件 | `label` 和只读 `code` |
| `input` 控件 | `label`、可选的 `value` 和 `multiline` |
| `select` 控件 | `label`、当前 `value` 和 `options`，选项最多 100 个，每项有 `value` 和 `label` |
| `image` 控件 | `label` 和 `png`，PNG 的字节数组，上限 1 MiB |

运行协议示例见 [面板示例插件](../examples/panel-demo/main.py)和[示例清单](../examples/panel-demo/plugin.json)。关联 `examples/panel-demo/` 的绝对目录后用「面板示例」打开。

面板首次出现在命令面板内。点击「在新窗口打开」后可以继续编辑表单、查看进度或取消当前任务，原窗口可收起。新视图的 `value` 用来更新表单字段，插件可回显当前值或返回重置后的值。图片在本地解码，最大尺寸为 2048 × 2048 像素。
