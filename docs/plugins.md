# 本地命令插件

命令面板根据搜索词和附件筛选插件命令。应用搜索和 Windows 系统入口由 Rust 实现。插件由本机 Python 子进程执行。

命令面板术语和后续插件界面方案见[插件开发设想](plugin-development.md)。

## 使用内置插件

Windows 安装版已包含 Python 运行时和内置插件。通过源码运行时，按[启用 Python 插件](../README.md#启用-python-插件)配置虚拟环境。

| 插件 | 输入条件 | 输出 |
| --- | --- | --- |
| [计算器](../plugins/calculator/plugin.json) | 无附件时输入公式，例如 `1+2` | 命令列表直接显示结果，点击或按回车可复制 |
| [转换工具](../plugins/utilities/plugin.json) | 无附件时输入下表中的工具命令 | 预览随输入更新，点击结果或按回车复制 |
| [翻译](../plugins/translation/plugin.json) | 无附件时直接输入原文 | 中文默认译成英文，其他受支持语言默认译成中文 |

计算器支持小数、括号、四则运算、乘方（`^` 或 `**`）和取余（`%`），也接受全角数字及常见的 `×`、`÷`、`−`。公式可用 `=` 开头。未完成的公式不显示结果，除以零等运算错误会在命令列表里提示。

### 转换工具

| 操作 | 示例 |
| --- | --- |
| 单位 | `unit 10 km to mi` 或 `unit 32 f to c`。支持长度、质量、时长、字节和温度 |
| 进制 | `base ff 16 to 10` 或 `base 0xff to 2`，支持 2 至 36 进制 |
| 时间戳 | `ts 1700000000` 转为 UTC 日期时间，`ts 2023-11-14T22:13:20Z` 转为 Unix 秒。`tsms` 明确使用毫秒，`ts` 自动识别绝对值至少 1000 亿的数字为毫秒。无时区的日期时间按 UTC 解释 |
| Base64 | `b64 encode AURIX` 或 `b64 decode QVVSSVg=`，按 UTF-8 文本处理 |
| URL | `url encode 中文 &` 或 `url decode AURIX%20tools`，按 UTF-8 百分号编解码 |
| JSON | `json {"name":"AURIX"}`，预览前两行并复制完整的两空格缩进结果 |
| 颜色 | `color #2a9d8f`、`color rgb(42, 157, 143)` 或 `color hsl(173, 57.8%, 39.0%)`，预览色块并复制 HEX、RGB 和 HSL |

输入有误时，候选列表会显示如何修正。回车保留当前输入，便于继续修改。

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
| `attachments.kinds` | 允许的附件类型，当前面板可提供 `file`、`image`、`text` |
| `attachments.extensions` | 文件扩展名列表，包含前导点，匹配时忽略大小写 |
| `query.mode` | `any` 接受任意查询，`empty` 要求查询为空，`exact` 和 `prefix` 按 `values` 精确或前缀匹配 |
| `query.mode: "keyword"` | 匹配 `values` 中的首个空白分隔词，忽略大小写。用于以独立关键词调用并接受后续参数的命令 |
| `query.mode: "characters"` | 接受由 `allowed` 字符串中的字符和空白组成的非空查询 |
| `query.mode: "language"` | `language` 为 `any` 时匹配包含任意语言文字的查询。指定 `zh` 时匹配含汉字的查询，指定 `en` 时匹配含英文字母且无汉字的查询。这类命令排在其他匹配项之后 |

`exact` 和 `prefix` 也接受中文命令标题及匹配值的全拼或拼音首字母。例如「问候」可用 `wenhou` 或 `wh` 匹配。

命令的 `trigger` 默认为 `invoke`，选中后才执行。设置为 `responsive` 后，命令匹配时会在输入短暂停顿后执行。返回文本会显示在命令列表中，空字符串隐藏此项，`PluginError` 显示为错误提示。响应式命令只应读取输入并计算结果，因为编辑查询时可能反复执行。当前宿主丢弃过期的预览，选中结果只会复制文本。

## Python 入口

```python
def run(command_id, attachments, query, progress):
    return "你好，AURIX！"
```

- `command_id` 是清单中选中的命令 ID，`query` 是选中时的输入。
- `attachments` 是字典列表。文件和图片使用 `path` 保存绝对路径，剪贴板图片以临时 PNG 文件传入。文字附件使用 `text` 保存内容。
- 调用 `progress("正在处理")` 更新状态，返回字符串作为结果。可从 `xl_tools_runtime.protocol` 导入 `PluginError`，抛出后面板会显示错误消息。

Rust 与 Python 桥接包通过 UTF-8 JSON 行传递请求、进度、结果和错误。插件的普通标准输出会重定向到标准错误。单次执行的超时为 60 秒，单条协议消息的大小上限为 8 MiB。
