# 用 WebView2 编写独立窗口插件

只展示本地内容、处理时间或做前端计算，可以只写 HTML、CSS 和 JavaScript。需要调用 Python 库时，增加 Python 后端和方法清单。两种方式都不需要插件作者编写 Rust。简单表单可继续使用[声明式界面](plugins.md)。

## 从模板创建

在仓库根目录运行以下命令，分别创建纯页面和带 Python 后端的插件。名称同时用作插件 ID 和默认搜索关键词，初始版本为 0.1.0。

~~~powershell
uv run scripts/aurix_plugin.py create my-clock --template webview
uv run scripts/aurix_plugin.py create my-tree --template webview-python
uv run scripts/aurix_plugin.py validate my-clock
uv run scripts/aurix_plugin.py pack my-tree
~~~

将 my-clock 关联为开发目录，或导入 my-tree/dist/my-tree-0.1.0.aurix。启用后搜索 `my-clock` 或 `my-tree`。创建命令不会覆盖已有目录。

## 跑通示例

Windows x64 需要较新的 Microsoft Edge WebView2 Evergreen Runtime。安装包附带加载器，未捆绑浏览器。开发和安装端均可直接使用示例中的静态文件，无需 Node.js。若使用前端框架，请自行构建并仅发布产物。

~~~powershell
uv run scripts/aurix_plugin.py validate examples/web-clock
uv run scripts/aurix_plugin.py pack examples/web-clock
uv run scripts/aurix_plugin.py pack examples/web-json
~~~

在插件管理页导入各自 dist 目录下的 .aurix 文件，核对权限和来源，启用后搜索 `clock` 或 `tree` 并执行。也可以关联开发目录并在改动后重新加载。CLI 的 dev 命令不能呈现桌面窗口。参见[安装与回退](plugin-packaging.md)。

- [本地时钟](../examples/web-clock/plugin.json)省略 backend 和 methods。浏览器在本地更新时间。
- [JSON 树形编辑器](../examples/web-json/plugin.json)通过 inspect 方法让 Python 校验、格式化并报告节点数。可取消后重新执行。

## 清单

以下为带 Python 的最小示例。入口自动加入包，其他静态文件逐个列入 resources。

~~~json
{
  "id": "web-json",
  "version": "1.1.0",
  "name": "JSON 树形编辑器",
  "frontend": {
    "kind": "webview",
    "style": "default",
    "entry": "ui/index.html",
    "mode": "detached",
    "methods": [
      "inspect"
    ]
  },
  "resources": [
    "ui/style.css",
    "ui/editor.js"
  ],
  "commands": [
    {
      "id": "open",
      "title": "JSON 树形编辑器",
      "keywords": [
        "tree"
      ],
      "match": {
        "features": ["json"],
        "attachments": {
          "max": 0
        }
      }
    }
  ],
  "backend": {
    "runtime": "python",
    "entry": "editor.py"
  }
}
~~~

| 字段 | 约定 |
| --- | --- |
| frontend.kind、entry、mode | 固定为 webview、ui/index.html、detached。只开放独立窗口 |
| frontend.style | 可选。新模板使用 `default`。也可用 `minimal`、`custom`。省略保留原有内容样式。详见[窗口与组件](plugin-window-ui.md) |
| width、height、resizable | 在 frontend 设置默认值，windows 中可逐项覆盖。逻辑宽度 320–3840，默认 900。高度 240–2160，默认 600。默认允许调整大小 |
| frontend.methods | 最多 32 个不同的方法名，字母开头，最长 64 字节。非空时必须提供 Python 后端，名称对应入口模块的 METHODS |
| resources | 页面只可访问 ui/ 下声明的 js、css、png、jpg、jpeg、webp、ico。路径使用正斜线与 ASCII 字母、数字、点、下划线或连字符。不要使用隐藏路径、链接、其他 HTML 或目录通配。含入口合计最多 16 MiB |
| commands | 页面收到命令 ID 和最多 8 KiB 的正文。设置 `match.attachments.max` 为 0，当前不传附件或活动窗口信息 |

## 多窗口和内存路由

[文本工具箱](../examples/web-tools/plugin.json) 用一个 `ui/index.html` 提供四条命令。每个窗口独立加载这份入口，各有自己的 JS 环境、内存路由和临时浏览资料。切换工具时不修改地址、不重新加载页面。插件可以用原生 JS 映射、Vue 的 `createMemoryHistory()` 或 React 的内存路由。

~~~powershell
uv run scripts/aurix_plugin.py validate examples/web-tools
uv run scripts/aurix_plugin.py pack examples/web-tools
~~~

关联开发目录或导入生成的包，启用后按下表顺序执行。示例使用临时文本，不会写入文件。JSON 功能使用浏览器的 JSON 解析器，重复键和大整数可能丢失信息。

| 输入 | 窗口 | 内存路由 | 预期结果 |
| --- | --- | --- | --- |
| 输入 `{"a":1}`，选择文本工具箱的格式化命令 | json | `/json/format` | 新建窗口，选中「格式化」，点「执行」展开文本 |
| 搜索 `encode`，在打开的窗口输入「你好」 | base64 | `/base64` | 新开窗口，原 JSON 保留 |
| 搜索 `compact` 并选择压缩命令 | json | `/json/compress` | 激活原窗口，保留文本，选中「压缩」，点「执行」处理 |
| 两次选择 `note`，分别在窗口中输入「甲」「乙」 | editor | `/editor` | 新开两个编辑器，草稿独立 |
| 输入 `{"b":2}`，选择文本工具箱的格式化命令 | json | `/json/format` | 四窗满额仍可复用。点「保留当前内容」可拒绝切换 |

### 声明窗口

在清单顶层增加非空的 `windows` 数组。每个定义必须有插件内唯一的 `id`，使用 ASCII 字母、数字、下划线或连字符。可选的 `title` 默认为插件名，标题栏仍显示插件 ID。窗口不能单独覆盖入口或开放后端方法。

- `instance: "single"` 是默认值。同一插件中指向相同窗口 ID 的命令共用实例，即使路由不同。再次执行会尝试还原窗口并激活它。Windows 限制前台切换时，宿主闪烁窗口提示。
- `instance: "multiple"` 每次创建新实例。两个实例即使路由相同，也有不同的 `instanceId`。
- 每条命令同时声明 `window` 和 `route`。前者引用本插件的窗口 ID。后者为最长 256 字符的路径，可用 `/` 或 `/json/format` 这样的静态路径。每段使用与窗口 ID 相同的字符集。不允许空段、点段、查询串、片段和外部网址。输入用 `query` 传递。
- 省略 `windows` 的旧插件不声明 `window` 或 `route`，重开时仍替换旧窗口。旧宿主会拒绝新字段，分发时请注明需要支持多窗口的宿主版本。降级前先恢复使用旧协议的插件包。

### 首次加载与后续命令

宿主将初始命令注入 `window.aurix`。先渲染初始内容，再注册唯一的 `onCommand` 处理器。注册即通知宿主应用已就绪。初始命令只处理一次，应用启动期间收到的后续命令按序到达。可参考[完整脚本](../examples/web-tools/ui/app.js)。

~~~js
async function start() {
    await render(aurix);
    const unsubscribe = aurix.onCommand(async next => {
        // 由插件决定保留、替换、询问用户或拒绝。
        if (!routes.has(next.route)) return false;
        return await render(next);
    });
    return unsubscribe;
}
~~~

上例的 `render` 和 `routes` 由应用提供。在入口调用 `start()`。未知路由应显示可恢复的提示。只将路由用作已注册组件的键，不要直接拼接资源路径或后端方法名。

| 接口 | 语义 |
| --- | --- |
| `aurix.windowId`、`aurix.instanceId` | 只读的窗口定义 ID 和本次实例 ID。实例 ID 不用于授权 |
| `aurix.command`、`aurix.query`、`aurix.route` | 最近接受的宿主命令、输入和目标路由。页面内部跳转不会改写这些值 |
| `aurix.onCommand(handler)` | 返回取消订阅函数。参数是冻结的快照，含上述五个字段和实例内递增的 `deliveryId`。同一路由有新输入时仍会调用 |
| `true` 或异步返回 `true` | 插件已完成切换，SDK 更新快照并确认。随后触发 `window` 的 `aurix-command` 事件，`event.detail` 为新快照 |
| `false` | 插件拒绝本次命令，原快照保留，继续接收下一条命令。插件应在修改页面和草稿前作出判断 |
| 抛出异常、未返回布尔值或没有处理器 | 报告处理失败，原快照保留。宿主不会自动撤销插件自己的 DOM 修改 |

处理器运行期间，`aurix.call()` 仍归属原命令，可用于保存草稿。新命令的后端工作放在 `aurix-command` 事件中。宿主按窗口等待在途调用结束，同插件 Python 请求共用串行 Worker 队列。关窗只取消本实例的任务。

每个单实例窗口可额外排队 8 条命令。初次订阅或单次交付超过 60 秒没有确认时，宿主保留窗口，清空尚未发出的命令，暂停新投递。收到对应的迟到确认后可以再次调用。宿主不会重放结果未知的操作。手动重试前请先检查窗口内容。

## 页面接口

使用外部脚本，例如在 HTML 中加载同目录的 editor.js。宿主在顶层入口注入 `window.aurix`，提供只读的 `command`、`query`、`methods`。WebView 保留 `aurix.query` 字段，值为传入的正文字符串。通过 `aurix.command` 判断执行哪条命令。页面不需要导入 SDK 文件。以下调用配合示例的 [editor.py](../examples/web-json/editor.py) 使用。

~~~js
const controller = new AbortController();
document.querySelector('#cancel').onclick = () => controller.abort();
async function inspect(text) {
  try {
    const result = await aurix.call('inspect', {text, slow: true}, {
      signal: controller.signal,
      onProgress: message => console.log(message),
      onStream: chunk => console.log(chunk.nodes)
    });
    document.querySelector('output').textContent = result.text;
  } catch (e) {
    document.querySelector('output').textContent =
      e.name === 'AbortError' ? '已取消' : e.message;
  }
}
~~~

每次重试创建新的 AbortController。也可用 aurix.cancel() 取消当前任务。每个窗口仅允许一项在途调用，等 Promise 结束后再发下一项。参数与结果为 JSON，单条消息包含信封最多 64 KiB。消息队列满时可能关闭会话。将用户文本赋给 textContent，避免拼接 HTML。

## 窗口与组件

独立窗口由宿主绘制无边框标题栏。工具名、插件身份和系统按钮始终在页面之外。内容区只负责业务界面。标题栏、系统关闭及旧窗口替换均支持可选的 `aurix.onBeforeClose()`。详见[默认样式、交互组件与关闭事件](plugin-window-ui.md)。

## 主题与样式

布局、状态和验收遵循 [UI 开发规范](ui-design.md)。以下变量由宿主设置，插件无需自行复制深色主题。

DOMContentLoaded 时设置根元素 data-aurix-theme，值为 dark 或 light。CSS 可使用 var(--aurix-bg)、--aurix-surface、--aurix-text、--aurix-muted、--aurix-accent 和 --aurix-border。监听 window 的 aurix-theme 事件，通过 event.detail 取得新主题。

深色主题直接使用原生 SDK 的颜色。以下扩展变量在深色和浅色模式下均可使用：

- 输入框与按钮：`--aurix-field`、`--aurix-button`、`--aurix-hover`、`--aurix-selected`。
- 强调色上的文字与状态色：`--aurix-on-accent`、`--aurix-error`、`--aurix-warning`。
- 尺寸：`--aurix-control-height`、`--aurix-radius`、`--aurix-padding`、`--aurix-body-size`、`--aurix-caption-size`（含 px 单位）。
- 过渡时长：`--aurix-duration`（含 ms 单位）。仅在 `prefers-reduced-motion: no-preference` 下启用非必要动画。

兼容旧宿主时请提供回退值，例如 `border-radius: var(--aurix-radius, 8px)`。

## 生命周期与限制

所有插件合计最多同时保留四个 WebView 窗口，包含正在启动和退出的窗口。满额时可复用已打开的单实例，新增窗口需要等一个实例退出。禁用、重载发生变化的插件、更新、回退、卸载和退出时撤销相关会话。窗口使用临时浏览资料，持久数据应由后端按插件数据约定管理。更新前保存编辑内容，回退只切换代码版本。

宿主只提供本包入口、已校验的内存资源及按模式开放的内置样式，限制外部导航、内联脚本、浏览器新窗口、下载、网络请求、拖放和剪贴板。不要依赖浏览器缓存、远端 CDN 或本地文件 URL。前端没有读取凭据、配置或任意宿主方法的接口。后端只能返回允许页面看到的数据。已知密钥匹配无法识别编码或拆分后的泄露，Python 仍以当前用户权限运行。只安装可信插件。

如果无法打开页面，请检查插件日志、加载器和 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。排障时可在启动前设置环境变量 AURIX_DISABLE_WEBVIEW=1 并完全重启应用。此时扫描会报告 WebView 不兼容。移除变量并重启即可恢复。
