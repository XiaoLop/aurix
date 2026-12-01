# 本地命令插件

命令面板根据搜索词和附件筛选插件命令。应用搜索和 Windows 系统入口由 Rust 实现。插件由本机 Python 子进程执行。

命令面板术语和后续插件界面方案见[插件开发设想](plugin-development.md)。

## 使用内置插件

Windows 安装版已包含 Python 运行时和内置插件。通过源码运行时，按[启用 Python 插件](../README.md#启用-python-插件)配置虚拟环境。

| 插件 | 输入条件 | 输出 |
| --- | --- | --- |
| [计算器](../plugins/calculator/plugin.json) | 无附件时输入公式，例如 `1+2` | 命令列表直接显示结果，点击或按回车可复制 |
| [翻译](../plugins/translation/plugin.json) | 无附件时直接输入原文 | 中文默认译成英文，其他受支持语言默认译成中文 |

计算器支持小数、括号、四则运算、乘方（`^` 或 `**`）和取余（`%`），也接受全角数字及常见的 `×`、`÷`、`−`。公式可用 `=` 开头。未完成的公式不显示结果，除以零等运算错误会在命令列表里提示。

### 配置翻译

1. 在火山引擎开通机器翻译资源 `volc.speech.mt`，从新版控制台获取 API 密钥。参阅[火山引擎机器翻译 API 文档](https://docs.volcengine.com/docs/doubao-voice/machine-translation-large-model-api-access-documentation?lang=zh)。
2. 在项目根目录的 `.env` 中设置 `AURIX_VOLCENGINE_API_KEY`。参阅[插件环境变量](#插件环境变量)。
3. 在命令面板直接输入原文。匹配的应用排在「翻译」前面，可用方向键选中「翻译」并按回车打开嵌入式功能面板。火山引擎会识别原文语种，简体或繁体中文默认译成英文，其他受支持语言默认译成简体中文。
4. 在面板内编辑原文，停止输入 0.5 秒后自动重新翻译。译文就绪时按回车或点「复制译文」，即可复制并清空输入。手动清空原文也会回到命令列表。

调用翻译命令时，原文会发送至火山引擎。每次翻译一条文本，单条上限为 1024 Tokens，超过上限请分段输入。

### 插件环境变量

在项目根目录创建 UTF-8 文件 `.env`，与 `Makefile` 放在一起。

```dotenv
AURIX_VOLCENGINE_API_KEY=填入你的火山引擎API密钥
```

开发版在每次启动插件子进程时读取项目根目录的 `.env`。已有的进程环境变量优先。文件使用一行一个 `NAME=value` 的格式，支持空行、以 `#` 开头的注释行和成对引号包裹的值。

`make package` 会把项目的 `.env` 原样放进安装包。安装版每次运行插件时，从 `aurix.exe` 同目录读取该文件。修改后再次执行命令即可生效。Git 会忽略项目根目录的 `.env`。安装包中的变量也可以被读取，包含真实密钥的安装包仅供自用。

## 添加插件

1. 在仓库的 `plugins/` 下创建独立的插件子目录，加入 `plugin.json` 和 Python 入口。
2. 如果插件需要第三方包，在根目录的 `pyproject.toml` 的 `[project.optional-dependencies]` 中声明依赖，用 `uv lock` 更新 `uv.lock`，再运行 `make sync-plugins`。这个命令会同步运行包和所有已声明的可选依赖。
3. 重启 AURIX 使其加载清单。清单错误记录在数据目录的 `plugins.log`。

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
| `attachments.kinds` | 允许的附件类型，包括 `file`、`image`、`text` 和 `window` |
| `attachments.extensions` | 文件扩展名列表，包含前导点，匹配时忽略大小写 |
| `attachments.appIds` | 唤起面板前的前台应用必须匹配其中一项。支持可执行文件名、完整路径和 Windows 应用用户模型 ID（AUMID），忽略大小写 |
| `query.mode` | `any` 接受任意查询，`empty` 要求查询为空，`exact` 和 `prefix` 按 `values` 精确或前缀匹配 |
| `query.mode: "characters"` | 接受由 `allowed` 字符串中的字符和空白组成的非空查询 |
| `query.mode: "language"` | `language` 为 `any` 时匹配包含任意语言文字的查询。指定 `zh` 时匹配含汉字的查询，指定 `en` 时匹配含英文字母且无汉字的查询。这类命令排在其他匹配项之后 |

`exact` 和 `prefix` 也接受中文命令标题及匹配值的全拼或拼音首字母。例如「问候」可用 `wenhou` 或 `wh` 匹配。

声明 `window` 时，命令需要一个前台窗口上下文。宿主将它计入 `min` 和 `max`，并附在文件、文字等显式附件之后。只声明 `appIds` 可筛选前台应用，例如 `{"appIds":["notepad.exe"],"max":0}`。需要在 Python 中读取窗口标题的命令可声明 `{"kinds":["window"],"appIds":["notepad.exe"],"min":1,"max":1}`。

命令的 `trigger` 默认为 `invoke`，选中后才执行。设置为 `responsive` 后，命令匹配时会在输入短暂停顿后执行。返回文本会显示在命令列表中，空字符串隐藏此项，`PluginError` 显示为错误提示。响应式命令只应读取输入并计算结果，因为编辑查询时可能反复执行。当前宿主丢弃过期的预览，选中结果只会复制文本。

## Python 入口

```python
def run(command_id, attachments, query, progress):
    return "你好，AURIX！"
```

- `command_id` 是清单中选中的命令 ID，`query` 是选中时的输入。
- `attachments` 是字典列表。文件和图片使用 `path` 保存绝对路径，剪贴板图片以临时 PNG 文件传入。文字附件使用 `text` 保存内容。
- 窗口附件使用 `kind: "window"`、`title` 和 `appId`。`appId` 优先使用 AUMID，其次使用可执行文件名。Windows 未提供标识时为 `null`。
- 调用 `progress("正在处理")` 更新状态，返回字符串作为结果。可从 `xl_tools_runtime.protocol` 导入 `PluginError`，抛出后面板会显示错误消息。

Rust 与 Python 桥接包通过 UTF-8 JSON 行传递请求、进度、结果和错误。插件的普通标准输出会重定向到标准错误。单次执行的超时为 60 秒，单条协议消息的大小上限为 8 MiB。
