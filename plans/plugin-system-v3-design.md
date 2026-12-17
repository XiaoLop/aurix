# AURIX 插件系统设计方案（V3）

设计草案 · 2026-12-16 · 代码基线 `9d9d46c` · [分阶段改造计划](plugin-system-v3-roadmap.md)

本文约定目标行为。第 1 节记录改造前基线。A1 已完成统一清单、发现与路由，见[A1 验收记录](plugin-system-a1-acceptance.md)。A2 已接入生命周期、管理页和可信开发目录，见[A2 自动化验收及未覆盖项](plugin-system-a2-acceptance.md)。A3 已接入独立配置、凭据管理、授权与翻译迁移，见[A3 验收记录](plugin-system-a3-acceptance.md)。A4 已接入截图翻译提供者选择与 Python 能力协议，见[A4 验收记录](plugin-system-a4-acceptance.md)。B1 已实现开发工具与归档校验，见[B1 验收记录](plugin-system-b1-acceptance.md)。B2 已接入本地包安装与版本管理，见[B2 验收记录](plugin-system-b2-acceptance.md)。后续阶段的能力仍以路线图为准。当前可运行的写法见[本地命令插件](../docs/plugins.md)和[插件交互说明](../docs/plugin-development.md)。V3 仅标识本轮设计稿。正式发布前只维护一套清单结构，开发目录和安装包共用校验规则。

## 1. 现有能力与设计边界

| 现状 | 保留与演进方向 |
|---|---|
| [注册表](../src/plugins.rs)扫描一个插件根目录，解析 V1、V2，比较清单和 Python 入口时间、大小 | 保留加载校验和局部刷新，增加来源、启停状态、依赖文件变更和错误条目 |
| [Python Worker](../src/plugins/python.rs)按插件复用，60 秒请求超时，300 秒空闲回收，单行消息上限 8 MiB | 保留 Windows Job Object、请求 ID 与取消机制，增加有界队列和按插件设置 |
| [Python 运行时](../python/xl_tools_runtime/__main__.py)支持 run、run_panel、on_action、METHODS，并加载共享环境文件 | 保留调用方式，逐步迁移到按插件提供配置的 SDK |
| [原生注册](../src/plugins/ui_registry.rs)和 [Rust SDK](../crates/aurix-plugin-sdk/src/lib.rs)负责内置 UI、Rust 后端和任务通信 | 沿用[原生 UI 架构](rust-ui-python-logic-plugin-architecture.md)的静态链接边界，复用已有 RPC |
| [插件设置页](../src/ui/settings/plugins.rs)列出有效插件、保存翻译密钥并展示共享日志 | 管理已发现的全部条目，按清单生成设置和诊断页 |
| [Windows 打包脚本](../scripts/package_windows.py)将四个内置插件和嵌入式 Python 随应用发布 | 保留整机安装包，单独设计用户插件的安装与更新 |

已有四个回归样本。计算器和转换工具使用 V1，验证响应式预览。翻译使用 V2 原生 UI 和 Python RPC，验证跨窗口任务。二维码使用 V2 原生 UI，无 Python 后端。另用 [panel-demo](../examples/panel-demo/) 和 [live-form](../examples/live-form/) 验证动态面板。

**目标体验**：开发者用 `plugin.json` 和 `main.py` 即可发布一个文本工具。用户可以查看来源、单独配置和关闭它。更新失败时仍可使用旧版本。复杂界面按需加载，未使用的插件不启动进程或浏览器。

首期范围为 Windows 桌面端、本地开发和可信来源的插件。暂缓在线市场、后台常驻服务、动态 Rust DLL、任意插件间直接调用和跨平台二进制分发。

## 2. 开发方式与宿主职责

| 开发方式 | frontend.kind | backend.runtime | 适合场景 | 发布方式 |
|---|---|---|---|---|
| Python 返回结果 | none | python | 计算、文本转换、预览 | 文件夹或 .aurix |
| Python 声明面板 | declarative | python | 表单、批处理、查询 | 文件夹或 .aurix |
| Rust 原生 UI | native_rust | python / rust / none | 翻译、二维码、深度系统集成 | 随应用编译和发布 |
| WebView2 | webview | python / none | 富文本、树形编辑器、图表 | C2 支持独立窗口与本地资源 |

开发者优先从第一行开始。需要控件时使用声明式 UI。遇到现有组件无法表达的复杂交互再评估 WebView。用户包不能绑定内置原生工厂或注册 Rust 后端。

```mermaid
flowchart TD
    UI[命令面板、截图、插件管理] --> Router[命令与能力路由]
    Router --> Registry[有效插件快照]
    Manager[扫描、安装、配置、启停] --> Registry
    Registry --> Session[宿主会话与任务调度]
    Session --> View[原生、声明式、可选 WebView]
    Session --> Worker[独立 Python Worker 或内置 Rust 任务]
    View --> Host[宿主接口与授权检查]
    Host --> Session
```

- 管理器记录所有安装项及失败原因。注册表只向运行路径提供已启用、兼容且获准运行的快照。目录扫描、包校验和进程等待均在 UI 线程外完成，持锁期间只交换快照。
- 路由负责输入匹配、排序和服务选择。会话持有插件 ID、命令 ID、插件代次、输入序号、视口及任务。前端切换沿用会话，旧代次结果不可写入新会话。
- 宿主管理剪贴板、用户选择的文件、配置、密钥和窗口。SDK 定义稳定调用约定。具体业务逻辑归插件，宿主不按插件 ID 编写通用排序或取图标逻辑。

## 3. 清单契约

### 3.1 最小插件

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
    "keywords": ["/upper", "大写"],
    "match": {
      "query": "^/upper\\s+.+$",
      "attachments": { "max": 0 }
    }
  }]
}
```

对应 `main.py` 复用现有入口签名。输入 `/upper hello world` 时预览 `HELLO WORLD`。

```python
def run(command_id, attachments, query, progress):
    parts = query.split(maxsplit=1)
    return parts[1].upper() if len(parts) == 2 else ""
```

### 3.2 带设置、能力和依赖的示例

下面以虚构的翻译服务演示字段组合。入口必须同时提供面板处理器和 `METHODS["translate"]`。域名、依赖和服务均为示意。

```json
{
  "id": "sample-translator",
  "name": "示例翻译",
  "version": "1.1.0",
  "description": "翻译选定的文字",
  "author": "示例作者",
  "icon": "assets/icon.png",
  "homepage": "https://example.com",
  "category": "productivity",
  "minAppVersion": "0.1.0",
  "backend": {
    "runtime": "python",
    "entry": "main.py",
    "requirements": "requirements.txt",
    "timeout": 30,
    "idleTimeout": 300
  },
  "frontend": { "kind": "declarative", "mode": "embedded_or_detached" },
  "commands": [{
    "id": "translate",
    "title": "翻译文本",
    "description": "/tr <文字>",
    "keywords": ["/tr", "/translate", "翻译"],
    "match": {
      "query": "^/(?:tr|translate)\\s+.+$",
      "attachments": { "max": 0 }
    }
  }],
  "settings": [
    { "key": "apiKey", "type": "secret", "label": "服务密钥", "required": true },
    { "key": "target", "type": "select", "label": "目标语言", "default": "zh",
      "options": [{ "label": "中文", "value": "zh" }, { "label": "英文", "value": "en" }] }
  ],
  "permissions": ["network"],
  "capabilities": [{ "id": "text.translate", "version": 1, "command": "translate", "method": "translate" }]
}
```

### 3.3 字段与校验

| 字段 | 必填或默认 | 说明 |
|---|---|---|
| keywords | 可选 | 插件级搜索词，适用于全部命令。多命令插件宜将专用别名写在对应命令下 |
| id | 必填 | 稳定身份。限 1–64 位小写 ASCII 字母、数字、连字符和下划线，首位为字母或数字。拒绝 Windows 保留设备名 |
| name、version | 必填 | 非空展示名、SemVer 发布版本。名称允许变更，ID 变更视为新插件 |
| description、author、category | 可选 | 简介、作者、分类。作者文本不代表来源已验证 |
| icon、homepage | 可选 | 内置图标标识或包内图标相对路径、用户主动打开的 HTTPS 主页。缺图回退通用图标 |
| minAppVersion | 可选 | 最低应用版本，安装和每次加载时检查。缺省仍需支持所用清单及功能 |
| commands | 必填 | 非空数组，同插件命令 ID 唯一。首版不支持纯后台服务 |
| frontend、backend | 各默认 none | 组合见第 2 节，不能同时为空 |
| settings、permissions、capabilities | 各默认空数组 | 配置结构、请求的访问范围、可由宿主调用的服务 |

清单核心字段严格校验，未知字段报告 JSON 路径和兼容建议。发布 JSON Schema 与 Rust 校验共用正反例。涉及文件的路径均相对于插件根目录，禁止越界和链接跳转。拒绝忽略大小写后的重复身份。不静默改名。

| 嵌套字段 | 约定 |
|---|---|
| resources | 可选文件和目录数组，使用包内相对路径。入口与文件图标自动纳入 |
| backend.runtime、entry | Python 必填包内 .py 入口。Rust 按内置注册表查找。none 禁止入口 |
| backend.requirements | 可选，指向锁定的依赖清单，详见第 7 节 |
| backend.timeout、idleTimeout | 单位秒，默认 60、300。初始允许范围分别为 1–300、0–1800，0 空闲时间表示完成后回收。超限报错 |
| frontend.kind、uiId、entry | native_rust 必须有注册的 uiId。webview 必须有本地 HTML 入口。其余类型不接受这两个字段 |
| frontend.mode | embedded、detached、embedded_or_detached，带面板时默认第三种。未支持的组合明确报错 |
| frontend.width、height、resizable | 独立窗口的建议逻辑尺寸和缩放开关，默认由宿主布局并允许缩放，限制在可用工作区内 |

### 3.4 命令与匹配

| 字段 | 行为 |
|---|---|
| id、title | 必填。命令 ID 沿用 SDK 标识规则。标题用于展示和普通搜索 |
| keywords | 可选。与插件级关键词合并去重，命令级在前。两级均为非空字符串数组，元素去除首尾空白后不能为空 |
| match | 可选。省略时通过名称、标题和关键词搜索，无额外附件限制 |
| match.query | 可选。非空的 Rust 正则表达式字符串，独立识别输入内容 |
| description、icon | 用法提示、独立图标，缺省继承插件图标 |
| trigger | 默认 invoke，用户确认后执行。responsive 只允许 Python 无面板预览，输入变化时合并重复请求 |
| preview | 可选 color，展示色块，复制原始结果 |
| quickTool | 指向同插件支持无附件独立打开的 invoke 命令，目标自指。先保持原生 UI 限制 |
| match.attachments | kinds 支持 text、file、image、window。extensions 使用带点扩展名，appIds 用于窗口过滤。min 默认 0，max 缺省无限制。纯输入工具显式写 max 为 0 |

**候选生成**

1. 先过滤不可用命令和不满足附件条件的命令。所有附件均须满足规则，窗口上下文按现有逻辑计数，执行前复核。仅声明附件规则的命令可在有符合条件的附件且输入为空时命中。
2. 普通搜索对规范化后的非空输入匹配插件名称、命令标题与关键词，保留拼音搜索。斜杠帮助展示并填入首个以 `/` 开头的关键词。跨插件同词可共存，展示来源及冲突提示。
3. 内容识别由宿主在加载或重载时通过 Rust `regex` 编译一次，输入变化时复用。对原始输入执行 `is_match`，默认允许子串命中。完整匹配用 `^` 和 `$`，空输入用 `^$`，忽略大小写用 `(?i)`。JSON 中反斜杠需转义，例如 `"^\\d+$"`。非法表达式报告插件、命令、字段路径及原因，其他插件照常加载。
4. 普通搜索与内容识别任一命中即可展示，同一命令只出现一次。声明了正则的响应式命令仅在正则命中时自动预览，未声明时按普通候选规则触发。输入 `/upper` 可找到命令，输入 `/upper hello` 才自动预览。执行时传原始输入。

**宿主排序**

- 保留应用搜索与系统入口的原有分组。插件组内先排用户置顶项，再按普通搜索精确命中、正则命中、前缀命中、包含命中分层。此顺序为建议初值。正则只提供独立的命中信号，不推断其精确程度。多路命中取最高层。
- 同层依次比较该关键词下的选择次数、命令累计使用次数、最近使用时间，最后按插件 ID 和命令 ID 稳定排序。禁用项立即退出候选，历史和置顶不能绕过过滤。
- 宿主仅在用户主动确认执行或采纳预览时计数一次。按稳定命令键在本地保存统计，关键词偏好仅记录命中的已声明关键词。正则命中不保存输入正文或参数。无历史或清空记录后使用默认顺序。

## 4. 设置、权限与服务

### 设置与数据

每项必填 `key`、`type`、`label`，键在插件内唯一。`required` 默认 false，`default` 必须符合类型。布尔值 false 和数字 0 是有效值。必填缺失时保留命令，选择后引导配置，禁止自动预览和服务调用。

| 类型 | UI 与存储 |
|---|---|
| string、textarea | 单行或多行文本，可限制长度 |
| boolean、number | 开关、数值输入。数字支持 min、max |
| select、multiselect | options 为 label/value 对，值唯一，持久化单值或值数组 |
| secret | 遮罩输入，不得声明默认值，不回填明文。未编辑表示保留，清除须显式操作 |
| file、directory、color | 后续扩展。使用宿主选择器，路径设置本身不授予额外访问权 |

- 用户数据按 `plugin-data/<id>/` 分开。普通值存入 `settings.json`，密钥使用 Windows 凭据管理器，按插件和键命名。设置文件只引用密钥版本。业务数据、缓存、日志分别进入 `data/`、`cache/`、`logs/`。
- 保存时校验整份配置，先写新凭据，再原子替换设置引用，成功后回收旧凭据。失败保留旧引用并清理临时值。只刷新受影响的 Worker。恢复默认和删除数据分别确认。
- 翻译迁移按现有优先级读取有效值，包括已显式清空的状态。只迁移已知服务键，校验成功后记录迁移版本。旧文件保留，提示用户其中可能仍有明文。重试不得覆盖新设置。
- 新 Worker 使用最小运行环境，按需提供本插件配置。旧插件使用兼容适配器，已知翻译变量仅提供给对应插件。用户自定义环境映射需明确选择，缺失时给出迁移提示。禁止把整个 .env 注入新插件。

### 权限与信任

`network`、`clipboard.read/write`、`files.read/write`、`storage`、`notification`、`window` 分别表示网络、剪贴板、文件、私有存储、通知、前台窗口上下文。读写是独立权限，如 `clipboard.read`。宿主对每次 SDK 请求检查来源、会话、授权范围和资源归属。用户主动通过宿主复制结果与插件自行写剪贴板分开处理。

**信任边界**：普通用户权限下的 Python 可以直接访问系统。Job Object 管理进程退出，环境白名单减少无关数据暴露，二者都不能限制任意 Python 代码的全部行为。授权面板必须明确此限制。未确认的包不能执行入口、依赖安装脚本或预览。仅开放可信本地来源，未验证发布者需明确提示。公开分发前单独评审签名、撤销、沙箱与受限运行策略。

### 能力与默认提供者

每个能力声明 `id`、整数 `version`、所属 `command` 和导出的 `method`。由宿主定义输入输出协议。首个协议 `text.translate@1` 接收 source、sourceLanguage、targetLanguage，返回 translation 文本。适配器处理内置服务的参数差异。服务调用按能力协议校验，无需伪造搜索输入。

截图翻译优先使用用户已选、已启用且兼容的提供者。首次出现多个提供者时由用户选择。只有唯一内置提供者可自动使用。显式选择持久化插件 ID、来源、命令和方法，变更后需要重新确认。已选服务不可用时提示重新选择，避免把文本自动发送给另一服务。无提供者时保留 OCR 文本和复制操作。界面可用性与服务注册分开，首期仅宿主可发起服务调用。

## 5. 运行协议与生命周期

### 开发接口

| 入口 | 调用和返回 |
|---|---|
| run(command_id, attachments, query, progress) | 返回文本。主动命令返回空字符串表示完成，响应式空结果隐藏预览 |
| run_panel(command_id, attachments, query, reporter) | 发布声明式面板，宿主渲染与维护表单 |
| on_action(command_id, attachments, query, action, reporter) | 校验动作和字段后更新面板，沿用当前会话 |
| `METHODS[method](params, reporter)` | JSON RPC。progress 报告进度，stream 发送中间结果，返回最终 JSON 值 |

继续使用按行 JSON、独立请求 ID 和 stderr 日志。新增 SDK 提供当前调用的只读配置、取消信号、授权文件和宿主操作。协议版本在 Worker 启动时协商，旧运行时继续走现有通道。每请求只有一个终态，成功、错误、超时、取消互斥。诊断包含插件、版本、命令、请求 ID、耗时和错误码，默认不记录原文、附件内容或凭据。

同一 Python 插件串行执行，不同插件可并行。队列初值建议每插件 16 项，预览按会话只保留最新一项。显式调用优先，满队列返回可重试的忙碌提示。超时从入队开始。取消先标记失效，运行中的 Python 请求无法及时结束时回收对应进程，未过期的排队请求可在新进程启动。内置 Rust 任务使用有界执行器和协作取消，超时后丢弃迟到事件，不能强杀线程。

### 管理界面和状态转换

管理页提供搜索、启用状态和异常筛选。列表展示名称、版本、来源、状态、命令数。详情页展示命令示例、设置、权限、日志和最近错误。内置插件可禁用，由应用更新。开发目录只可解除关联。用户安装包支持更新、回退和卸载。

| 操作或状态 | 注册及运行行为 |
|---|---|
| 发现、校验 | 读取静态信息，禁止执行插件。失败条目保留路径、原因和重试入口 |
| 启用 | 持久化用户选择，重建路由。空闲时不启动 Worker |
| 禁用 | 停止新调用，撤下候选、快捷工具及能力，取消旧任务，关闭相关面板，退出后仍保持禁用 |
| 重启 | 强制刷新单个 Worker 并递增代次，下次调用启动。纯原生插件只重建会话 |
| 重新扫描 | 比较清单、入口、本地模块和资源指纹，忽略缓存和用户数据。根目录读取失败保留旧快照。单项无效时撤下该项并展示原因 |
| 开发模式 | 仅监听显式选择的目录，防抖合并变更，复用扫描与刷新流程。不得自动执行刚发现的未知代码 |
| 连续异常 | 初值建议一分钟内三次进程异常退出后暂停自动调用，展示重试。业务输入错误不计入 |
| 退出 | 停止监听和调度，取消任务，回收 Worker 和 WebView，检查无残留子进程 |

禁用、重载和更新必须使旧事件失效，包括预览、独立窗口、截图调用、快捷入口和缓存结果。复制失败保留内容供重试。窗口交接保留输入、结果和任务，不重复提交。持久化状态写入失败时不得显示操作成功。

## 6. 文件夹加载与 .aurix 分发

| 位置 | 内容及所有权 |
|---|---|
| 资源目录/plugins/&lt;id&gt;/ | 应用自带，只随应用发布 |
| 用户数据/plugins/&lt;id&gt;/versions/&lt;version&gt;/ | 用户安装的不可变代码与静态资源 |
| 用户数据/plugin-state/&lt;id&gt;.json | 当前和上一版本指针、来源、权限声明、包和文件摘要、待清理记录 |
| 用户数据/plugin-data/&lt;id&gt;/ | 用户配置和业务数据，独立于版本 |
| 用户数据/plugin-runtime/&lt;id&gt;/&lt;version&gt;/ | 可重建的依赖目录，按解释器 ABI 隔离 |
| 用户数据/plugin-staging/ | 按 ID 暂存，扫描器忽略 |
| 用户选择的开发目录 | 原地读取，解除关联不删除源码 |

冲突策略为内置 ID 保留，用户插件不能覆盖。开发目录与现有 ID 冲突时显示冲突，用户显式选择隔离的开发实例后再运行。重复导入相同版本和摘要视为无操作。同版本不同摘要拒绝覆盖。升级需核对来源，未签名包每次更新都须重新确认，权限增加时展示差异。

### 包格式和工具

`.aurix` 为 ZIP。根目录必须有唯一 UTF-8 `plugin.json`，入口、模块、图标、静态页面和可选 `wheels/` 均使用包内相对路径。生成 `checksums.json` 记录载荷文件 SHA-256，排除摘要文件自身和保留签名文件。摘要用于发现损坏，不能证明作者身份。打包工具按统一清单校验，不补写格式版本或排序权重。

B1 已提供 `create`、`validate`、`dev` 和 `pack`，具体命令与归档契约见[打包指南](../docs/plugin-packaging.md)。B3 增加了精确锁定的离线 Wheel。静态页面与签名留待后续阶段。使用固定元数据的无压缩 ZIP，文件上限 5000，包体 100 MiB，展开 500 MiB。原始清单和载荷按字节保留，生成确定性摘要。默认输出 `dist/<id>-<version>.aurix`，开发目录无需打包。

### 安装、更新和回退

1. 文件选择、拖放和双击共用一个安装入口。静态预检根清单、版本、运行时、文件数量和大小。拒绝绝对路径、盘符、父目录、链接、特殊设备名和规范化重名。建议初值为包体 100 MiB、展开 500 MiB、文件 5000 个，实际解压累计计数。嵌套 Wheel 另做同等检查。
2. 展示来源、版本、信任状态、权限差异和依赖下载需求。确认前不执行代码。按插件 ID 加互斥锁，在同卷临时目录校验所有摘要、入口和资源，准备依赖。
3. B2 在用户确认后撤下旧会话，暂存期间该插件暂不可用。保留 SQLite 中的启停和提供者选择、独立配置中的授权，记录旧指针，移动新版本到独立目录，原子替换活动指针并重建注册表。保留原禁用状态。首次安装默认启用已获准且兼容的插件。
4. 提交失败恢复旧指针和授权。应用中断后按事务记录和有效指针恢复，清理未引用的暂存目录。首次运行失败显示错误并提供回退，避免自动重放有副作用的命令。
5. 保留上一版本及其依赖。配置升级前备份，破坏性数据迁移未定义逆操作时阻止自动升级。回退只恢复对应版本和兼容设置，外部服务调用及用户文件写入无法撤销。
6. 卸载先禁用并停止任务，再移除宿主管理的代码和依赖。默认保留个人数据，另行确认彻底清除凭据、设置和缓存。同 ID 重装须核实来源并经用户确认才能复用保留数据。

## 7. 依赖与 WebView 扩展

### Python 依赖

共享嵌入式解释器，每插件、每版本独立 Worker 和 packages 目录。导入顺序固定为受保护的运行时与标准库、插件模块、本插件依赖。禁用用户 site 和无关路径。安装版须验证嵌入式解释器路径配置，不能依赖系统 Python、pip 或 venv。

B3 实现见[验收记录](plugin-system-b3-acceptance.md)。 `requirements.txt` 采用受限锁定格式，直接和传递依赖均指定精确版本及 SHA-256。开发者可显式选择从 PyPI 补齐已锁定 Wheel，安装端只接受完整离线包。禁止源码构建、任意安装脚本及可执行路径配置。检查 Python 版本、ABI 和 Windows 架构。缺包、断网、哈希或平台不匹配均在切换版本前失败。解释器升级后重新校验和构建，单项失败不影响其他插件。

### WebView2

[C1 原型](plugin-system-c1-acceptance.md)仅在测试宿主运行，按需创建独立窗口。C2 的[正式清单与页面 SDK](../docs/plugin-webview.md)由宿主与打包工具共同校验。示例如下。

```json
{
  "frontend": {
    "kind": "webview",
    "entry": "ui/index.html",
    "mode": "detached",
    "width": 680,
    "height": 480,
    "resizable": true
  }
}
```

页面只加载本包构建产物，按插件隔离来源和浏览数据，默认关闭外部导航、弹窗及非必要宿主对象。JS 调用 `aurix.call(method, params)` 经 Rust 校验来源、会话、方法和载荷后转发当前插件的 METHODS。Promise 返回最终结果，进度和流式消息关联请求 ID。无后端时不开放调用。外部链接被阻止。宿主不向页面提供凭据接口，并拦截含已知明文密钥的结构化响应。

拒绝后续导航。每个独立窗口使用单独的宿主子进程与临时浏览资料目录。主进程通过匿名管道传送资源快照和消息，持有作业对象，负责会话、授权及 Python 调度。关闭时撤销会话、取消任务并回收窗口进程。运行时缺失时说明安装需求，其他插件继续可用。先验证输入法、焦点、快捷键、缩放与回收，再决定是否启用嵌入和跨窗口交接。

## 8. 兼容、诊断与发布条件

- 开发期移除 `schemaVersion` 和 `priority`。清单变更时同步更新内置插件和示例，保留命令键、历史与快捷键。旧结构按字段报错并提示修改，不做多版本解析或自动回写。
- 首次正式发布时冻结清单规范。未来首次出现不兼容变更时再评估引入格式版本，将首发无版本清单视为第一版。插件发布版本、能力版本与 Worker 协议各自独立。
- 诊断按插件及阶段筛选，区分清单、依赖、设置、权限、启动、协议和业务错误。建议每插件 3 份各 2 MiB 轮转日志。对错误、stderr、导出和界面统一脱敏，测试使用虚构密钥。第三方自行写出的任意内容无法保证完全脱敏。
- 发布前通过[改造计划](plugin-system-v3-roadmap.md)各阶段验证。队列、时间、包大小和日志上限均为建议初值，需按测试结果定稿。公开市场和不可信代码执行需单独立项。
