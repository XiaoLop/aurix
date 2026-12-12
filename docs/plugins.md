# 本地命令插件

命令面板根据搜索词和附件筛选插件命令。应用搜索和 Windows 系统入口由 Rust 实现。插件由本机 Python 子进程执行。

命令触发与功能面板的设计说明见[插件交互说明](plugin-development.md)。

## 使用内置插件

Windows 安装版已包含 Python 运行时和内置插件。通过源码运行时，按[启用 Python 插件](../README.md#启用-python-插件)配置虚拟环境。

| 插件 | 输入条件 | 输出 |
| --- | --- | --- |
| [计算器](../plugins/calculator/plugin.json) | 无附件时输入公式，例如 `1+2` | 命令列表直接显示结果，点击或按回车可复制 |
| [转换工具](../plugins/utilities/plugin.json) | 无附件时输入 `/` 查看用法，或直接输入下表中的 `/命令` | 预览随输入更新，点击结果或按回车复制 |
| [翻译](../plugins/translation/plugin.json) | 无附件时直接输入原文 | 支持选定语种及服务，自动模式下中文译成英文，其他受支持语言译成中文 |

计算器支持小数、括号、四则运算、乘方（`^` 或 `**`）和取余（`%`），也接受全角数字及常见的 `×`、`÷`、`−`。公式可用 `=` 开头。未完成的公式不显示结果，除以零等运算错误会在命令列表里提示。

### 转换工具

在命令面板输入 `/` 可列出所有转换工具命令及用法示例。

| 操作 | 示例 |
| --- | --- |
| 单位 | `/unit 10 km to mi` 或 `/unit 32 f to c`。支持长度、质量、时长、字节和温度 |
| 进制 | `/base ff 16 to 10` 或 `/base 0xff to 2`，支持 2 至 36 进制 |
| 时间戳 | `/ts 1700000000` 转为 UTC 日期时间，`/ts 2023-11-14T22:13:20Z` 转为 Unix 秒。`/tsms` 明确使用毫秒，`/ts` 自动识别绝对值至少 1000 亿的数字为毫秒。无时区的日期时间按 UTC 解释 |
| Base64 | `/b64 encode AURIX` 或 `/b64 decode QVVSSVg=`，按 UTF-8 文本处理 |
| URL | `/url encode 中文 &` 或 `/url decode AURIX%20tools`，按 UTF-8 百分号编解码 |
| JSON | `/json {"name":"AURIX"}`，预览前两行并复制完整的两空格缩进结果 |
| 颜色 | `/color #2a9d8f`、`/color rgb(42, 157, 143)` 或 `/color hsl(173, 57.8%, 39.0%)`，预览色块并复制 HEX、RGB 和 HSL |

输入有误时，候选列表会显示如何修正。回车保留当前输入，便于继续修改。

### 配置翻译

| 服务 | 配置 |
| --- | --- |
| 火山引擎（默认） | 开通 `volc.speech.mt`，在 AURIX 设置与工具中心的「插件与密钥」页填写并保存 API Key。下一次翻译会读取新值，留空保存可清除有效密钥。参阅[火山引擎机器翻译 API 文档](https://docs.volcengine.com/docs/doubao-voice/machine-translation-large-model-api-access-documentation?lang=zh)。 |
| Azure Translator | 在 `.env` 中设置 `AURIX_AZURE_TRANSLATOR_KEY`。区域或多服务资源还需设置 `AURIX_AZURE_TRANSLATOR_REGION`。参阅 [Azure Translator v3 文档](https://learn.microsoft.com/azure/ai-services/translator/text-translation/reference/v3/translate)。 |

在命令面板直接输入原文。匹配的应用排在「翻译」前面，可用方向键选中「翻译」并按回车打开面板。可以选择自动、简体中文、英语、日语或韩语。更改语种或服务后，面板用当前原文重新翻译。编辑原文仍按 0.5 秒防抖。译文就绪时，从原文输入框按回车或点「复制译文」可复制，成功后关闭嵌入面板、清空输入并收起命令面板。截图识别的译文页也提供同样选项。

原文会发送至所选服务。火山引擎每条文本上限为 1024 Tokens。设置中心保存密钥后会刷新翻译 Worker。

### 插件环境变量

在项目根目录创建 UTF-8 文件 `.env`，与 `Makefile` 放在一起。

```dotenv
AURIX_VOLCENGINE_API_KEY=填入你的火山引擎API密钥
```

每个 Worker 在初始化时读取 `.env`。设置中心把 `AURIX_VOLCENGINE_API_KEY` 保存到数据目录的 `.env`，该值优先于继承的同名环境变量和资源目录的配置。其他变量的优先级依次为继承的进程环境变量、AURIX 数据目录的 `.env`、应用资源目录的 `.env`。资源目录在开发版是仓库目录，在安装版是 `aurix.exe` 所在目录。文件使用一行一个 `NAME=value` 的格式，支持空行、以 `#` 开头的注释行和成对引号包裹的值。

`make package` 会把项目的 `.env` 原样放进安装包。Git 会忽略项目根目录的 `.env`。安装包中的变量也可以被读取，包含真实密钥的安装包仅供自用。

## 添加插件

1. 在仓库的 `plugins/` 下创建独立的插件子目录，加入 `plugin.json` 和 Python 入口。
2. 如果插件需要第三方包，在根目录的 `pyproject.toml` 的 `[project.optional-dependencies]` 中声明依赖，用 `uv lock` 更新 `uv.lock`，再运行 `make sync-plugins`。这个命令会同步运行包和所有已声明的可选依赖。
3. 在 AURIX 设置与工具中心或托盘菜单选择「重新加载插件」。设置中心显示已加载插件和最近诊断。清单错误及执行错误会写入数据目录的 `plugins.log`。

## 插件重载与 Worker 刷新

| 场景 | 宿主接口与结果 |
| --- | --- |
| 用户点击重新加载插件 | 调用 `Registry::reload(&mut self) -> ReloadReport`。`applied` 表示新扫描是否已应用，`changed` 返回新增、修改及移除的插件 ID，`diagnostics` 包含本次扫描的错误并追加到数据目录的 `plugins.log`。清单无效的插件从可用命令中移除。整个目录无法读取时继续使用上次成功扫描的清单。 |
| 设置中心保存翻译密钥 | 先提交 `.env` 更新，再调用 `Registry::refresh_workers(Some(&["translation"]))`。新 Worker 读取已提交的值，宿主的进程环境保持原值。 |
| 保存全局插件配置 | 写入成功后调用 `Registry::refresh_workers(None)` 并请求宿主重绘。空 ID 列表不会触发刷新。 |

`Launcher` 持有 `Arc<RwLock<Registry>>`，从设置中心提交更新时可获取 `write()` 守卫并调用上述方法。重载刷新清单或 Python 入口发生变化的 Worker。刷新会取消这些 Worker 尚未完成的请求，后续请求创建新进程并重读环境文件。重载检测到共享环境文件变更时会刷新 Python Worker。只编辑入口引入的模块时，可定向刷新对应 Worker。设置保存使用同目录替换时，先完成文件替换，再发出刷新。

开发版从构建时的仓库路径读取 `plugins/`，默认使用仓库中的 `.venv\Scripts\python.exe`。安装版从程序目录读取 `plugins\`，默认使用随附的 `python\python.exe`。两种版本都可用 `AURIX_PYTHON` 指定其他解释器的绝对路径。指定的解释器需包含运行包和所需依赖。本地插件代码以当前用户权限执行。

下面的清单声明一个无需附件的「问候」命令。

```json
{
  "schemaVersion": 1,
  "id": "hello-tools",
  "runtime": "python",
  "entry": "main.py",
  "commands": [
    {
      "id": "hello",
      "title": "问候",
      "description": "返回一条问候语",
      "match": {
        "attachments": { "max": 0 },
        "query": { "mode": "exact", "values": ["问候", "hello"] }
      }
    }
  ]
}
```

插件 ID 在注册表中唯一，命令 ID 在插件内唯一。ID 可使用 ASCII 字母、数字、连字符和下划线。`entry` 指向插件目录内的 Python 文件。

| 匹配字段 | 含义 |
| --- | --- |
| `attachments.min`、`attachments.max` | 附件个数下限和上限，默认下限为零，上限不限 |
| `attachments.kinds` | 清单识别 `file`、`image`、`text` 和 `window`。当前界面可添加文件和图片，宿主可提供窗口上下文 |
| `attachments.extensions` | 文件扩展名列表，包含前导点，匹配时忽略大小写 |
| `attachments.appIds` | 唤起面板前的前台应用必须匹配其中一项。支持可执行文件名、完整路径和 Windows 应用用户模型 ID（AUMID），忽略大小写 |
| `query.mode` | `any` 接受任意查询，`empty` 要求查询为空，`exact` 和 `prefix` 按 `values` 精确或前缀匹配 |
| `query.mode: "keyword"` | 匹配 `values` 中的首个空白分隔词，忽略大小写。用于以独立关键词调用并接受后续参数的命令 |
| `query.mode: "characters"` | 接受由 `allowed` 字符串中的字符和空白组成的非空查询 |
| `query.mode: "language"` | `language` 为 `any` 时匹配包含任意语言文字的查询。指定 `zh` 时匹配含汉字的查询，指定 `en` 时匹配含英文字母且无汉字的查询。这类命令排在其他匹配项之后 |

`exact` 和 `prefix` 也接受中文命令标题及匹配值的全拼或拼音首字母。例如「问候」可用 `wenhou` 或 `wh` 匹配。

声明 `window` 时，命令需要一个前台窗口上下文。宿主将它计入 `min` 和 `max`，并附在文件和图片附件之后。只声明 `appIds` 可筛选前台应用，例如 `{"appIds":["notepad.exe"],"max":0}`。需要在 Python 中读取窗口标题的命令可声明 `{"kinds":["window"],"appIds":["notepad.exe"],"min":1,"max":1}`。

命令的 `trigger` 默认为 `invoke`，选中后才执行。设置为 `responsive` 后，命令匹配时会在输入短暂停顿后执行。返回文本会显示在命令列表中，空字符串隐藏此项，`PluginError` 显示为错误提示。响应式命令只应读取输入并计算结果，因为编辑查询时可能反复执行。当前宿主丢弃过期的预览，确认复制成功后，命令面板会清空输入并自动收起。

颜色类命令可以声明 `"preview": "color"`。当预览文本以 `#RRGGBB` 开头时，命令列表显示对应色块。

### 清单版本 2

版本 1 继续使用顶层 `runtime` 和 `entry`，宿主按 Python 后端和声明式前端处理。版本 2 将这两项拆成 `frontend` 和 `backend`，省略时各自采用 `none`。

| 字段 | 取值和行为 |
| --- | --- |
| `frontend.kind` | `declarative` 接收 Python `view`。 `native_rust` 需要已静态注册的 `uiId`。 `none` 用于直接返回文本的 Python 命令。 |
| `frontend.mode` | 原生 UI 可使用 `embedded`、`detached` 或默认的 `embedded_or_detached`。 |
| `backend.runtime` | `python` 需要插件目录内的 `entry`。原生 UI 可使用已注册的 `rust` 后端，或用 `none` 仅在本地绘制。 |

完整清单见 [翻译插件](../plugins/translation/plugin.json)和[实时筛选示例](../examples/live-form/plugin.json)。

## Python 入口

```python
def run(command_id, attachments, query, progress):
    return "你好，AURIX！"
```

- `command_id` 是清单中选中的命令 ID，`query` 是选中时的输入。
- `attachments` 是字典列表。文件和图片使用 `path` 保存绝对路径，剪贴板图片以临时 PNG 文件传入。文本附件使用 `text` 保存原文。
- 窗口附件使用 `kind: "window"`、`title` 和 `appId`。`appId` 优先使用 AUMID，其次使用可执行文件名。Windows 未提供标识时为 `null`。
- 调用 `progress("正在处理")` 更新状态，返回字符串作为结果。可从 `xl_tools_runtime.protocol` 导入 `PluginError`，抛出后面板会显示错误消息。

Rust 与 Python 桥接包通过 UTF-8 JSON 行传递请求、进度、结果和错误。插件的普通标准输出会重定向到标准错误。宿主按插件 ID 复用进程，同一插件的请求串行执行。插件入口在 Worker 启动后加载，模块变量可能跨请求保留，请在每次调用中重新初始化请求级状态。请求提交后最多等待 60 秒，单条协议消息的大小上限为 8 MiB。取消、超时或崩溃时宿主回收该进程，下次请求会启动新进程。空闲 5 分钟也会回收进程。

直接调用 `python -m xl_tools_runtime --entry ...` 时仍可通过 stdin 发送一条请求并关闭 stdin。宿主加 `--worker` 后可在同一连接上发送多条请求。

## View 和 Action 协议

协议版本仍为 `1`。每条请求带有唯一的 `requestId` 以及 `commandId`、`query`、`attachments`。普通调用使用 `type: "invoke"`，省略 `type` 时也按普通调用处理。所有响应回显当前 `requestId`，进度和视图可在一条请求中发送多次，`result` 或 `error` 负责结束该请求。

插件可提供 `run_panel(command_id, attachments, query, reporter)` 接收普通调用。在其内部调用 `reporter.view({...})` 发出 `type: "view"` 响应的 `view` 对象，调用 `reporter.progress(message)` 更新进度。交互插件可以返回字符串或 `None`，后者发送空结果并完成请求。只提供原有 `run(command_id, attachments, query, progress)` 的插件继续返回结果字符串。

插件可提供 `on_action(command_id, attachments, query, action, reporter)` 处理动作。动作请求使用 `type: "action"` 和 `action` 对象，其中 `panelId` 标识当前面板实例，`actionId` 为按钮 ID，`fields` 为字段 ID 到当前字符串值的映射。每次动作都分配新的 `requestId`，同一个面板的 `panelId` 在首次调用后保持一致。插件可以根据动作发出新视图、进度和结果，也可抛出 `PluginError`。插件应使用传入字段保存表单状态，便于 Worker 重新启动后继续处理动作。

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

运行协议示例见 [面板示例插件](../examples/panel-demo/main.py)和[示例清单](../examples/panel-demo/plugin.json)。可将 `examples/panel-demo/` 复制到开发实例的 `plugins/`，重新加载清单后用「面板示例」打开。

面板首次出现在命令面板内。点击「在新窗口打开」后可以继续编辑表单、查看进度或取消当前任务，原窗口可收起。新视图的 `value` 用来更新表单字段，插件可回显当前值或返回重置后的值。图片在本地解码，最大尺寸为 2048 × 2048 像素。
