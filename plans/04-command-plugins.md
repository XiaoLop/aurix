# 中央命令面板 · Rust 与 Python 插件计划

中央窗口接收输入框文字和一组附件，根据插件声明显示可用命令。用户选中命令后，面板执行对应操作并显示结果。本计划沿用 [中央命令面板计划](02-command-palette.md) 的唤起、键盘导航和中文输入法行为，补充附件、插件匹配及执行机制。

## 职责与目录

```text
src/
  main.rs
  ui/                          中央窗口、候选项和附件预览
  plugins.rs                   插件注册、命令匹配和执行分发
  plugins/
    python.rs                  Python 子进程和消息处理
  platform/                    Windows Shell、窗口与原生输入
python/
  pyproject.toml
  xl_tools_runtime/
    __main__.py                Python 统一入口，加载插件并执行命令
    protocol.py                请求解析、进度、结果和错误输出
plugins/
  pdf-tools/
    plugin.json                插件及命令声明
    main.py                    PDF 处理和命令分派
pyproject.toml                 Python 项目及插件的可选依赖
uv.lock                        Python 依赖版本和校验值
```

Rust 宿主负责输入采集、候选匹配、任务状态和 Windows 原生操作。Python 公共代码写在 `python/xl_tools_runtime/`，负责加载插件和处理通信协议。具体功能写在 `plugins/<插件名>/`，一个插件可以注册多条命令。应用搜索和系统入口由 Rust 的 Windows 应用索引提供。

## 输入与插件声明

- `attachments` 是用户附加的对象列表。文本来自剪贴板，图片来自粘贴或截图，文件来自拖入操作，运行中的程序通过窗口选择器加入。窗口附件携带应用标识和窗口标识。需要分析窗口画面时，先在面板里预览要提交的截图。
- `query` 是输入框里的原始文字，可以为空。比如粘贴英文段落后输入「翻译成中文」，段落在附件里，任务要求在 `query` 里。

```json
{
  "schemaVersion": 1,
  "id": "pdf-tools",
  "runtime": "python",
  "entry": "main.py",
  "commands": [
    {
      "id": "extract-text",
      "title": "提取 PDF 文本",
      "description": "读取 PDF 中可选中的文字",
      "match": {
        "attachments": { "kinds": ["file"], "extensions": [".pdf"], "min": 1, "max": 1 },
        "query": { "mode": "any" }
      }
    },
    {
      "id": "summarize",
      "title": "总结 PDF",
      "description": "根据输入的要求总结文档",
      "match": {
        "attachments": { "kinds": ["file"], "extensions": [".pdf"], "min": 1, "max": 1 },
        "query": { "mode": "prefix", "values": ["总结", "概括"] }
      }
    }
  ]
}
```

宿主在启动时校验配置。插件 ID 全局唯一，命令 ID 在插件内唯一，入口路径位于插件目录内。单个插件配置错误时，记录错误并继续加载其他插件。

每条命令的附件和文字条件同时满足时，才进入候选列表。附件规则作用于当前整组附件，可声明类型、扩展名、应用标识和数量范围。文件扩展名按大小写不敏感比较。`query` 首版支持 `any`、`empty`、`exact` 和 `prefix`，其中 `any` 包含空字符串。匹配时可去掉首尾空格，执行时传递原文。

静态命令由配置直接生成。应用和系统入口的候选来自 `AppIndex`，选中后交给 Windows 启动。面板沿用现有的精确、前缀和包含排序规则处理应用名。输入、附件或索引更新时，面板重新计算候选。匹配在 Rust 内完成，用户主动执行时才启动外部进程。

## Rust 与 Python 通信

首版每次执行启动一个 Python 子进程。Rust 使用明确的解释器路径和独立参数启动 `python.exe -X utf8 -u -m xl_tools_runtime`，并传入插件入口的绝对路径。进程间使用 UTF-8 JSON Lines。

- `stdin` 接收一条带换行的请求，随后关闭输入。请求包含协议版本、请求 ID、命令 ID、附件和原始输入框内容。
- `stdout` 输出零条或多条 `progress` 消息，最后输出一条 `result` 或 `error`。每条消息携带请求 ID。
- `stderr` 用于日志和异常信息。Rust 在后台并行读取两个输出流并回收进程，界面显示进度、结果或可理解的错误。

```jsonl
{"version":1,"requestId":"42","commandId":"extract-text","attachments":[{"kind":"file","path":"D:/docs/report.pdf"}],"query":""}
{"requestId":"42","type":"progress","message":"正在提取 PDF 文本"}
{"requestId":"42","type":"result","text":"提取出的文本"}
```

拖入文件传绝对路径，剪贴板文本随 JSON 传输。粘贴图片和窗口截图写入本次任务的临时目录，再传文件路径。宿主管理临时目录，在任务结束且相关文件不再被结果引用时清理。超时、用户取消、无效响应或子进程意外退出时，宿主结束任务并保留面板输入，供用户检查和重试。

## 实施顺序

1. **命令注册与分发。** 在命令面板展示插件命令、Windows 应用和系统入口，支持键盘导航和执行。
2. **附件与本地匹配。** 接入剪贴板文本、粘贴图片和文件拖放。展示可移除的附件，按类型、数量及输入文字刷新命令列表。
3. **Python 执行链路。** 实现公共运行包、Rust 子进程管理和 JSON 协议。用「提取 PDF 文本」验证从拖入、匹配、执行到结果展示的全流程。开发阶段用 uv 同步项目虚拟环境。
4. **窗口和 AI。** 增加窗口选择、截图预览与 AI 命令。用户确认执行后才提交当前文字和可见附件。首个 AI 用例为按用户要求总结 PDF，随后复用同一套附件机制处理图片和截图。
5. **Windows 分发。** 用 `make package` 构建 x64 Windows 安装包。安装包包含固定版本的 Python 解释器、公共运行包和 uv 锁定的插件依赖。用未安装 Python 的 Windows 环境验收。打包步骤见[构建 Windows 安装包](../README.md#构建-windows-安装包)。

## 验收条件

- 输入 Windows 索引中的应用名称可看到候选并启动，中文输入法确认候选字词时不会触发命令。
- 粘贴图片后出现适用命令。拖入 PDF 后出现 PDF 命令；输入「总结」时出现对应命令。移除附件后，依赖该附件的候选随即消失。
- 同一个 Python 插件可以通过两个不同命令 ID 分派到各自处理函数。配置错误的插件不会影响其他候选。
- 含中文和空格的路径及输入能完整传递。执行时界面可以继续响应，进度、完成、失败和取消都能正确反馈。
- 选定窗口后能预览将要提交的截图。AI 请求只包含用户本次选择提交的文字和附件。
- 正式安装包在系统未安装 Python 时仍能运行随附插件。
