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

将 my-clock 关联为开发目录，或导入 my-tree/dist/my-tree-0.1.0.aurix。启用后搜索 /my-clock 或 /my-tree。创建命令不会覆盖已有目录。

## 跑通示例

Windows x64 需要较新的 Microsoft Edge WebView2 Evergreen Runtime。安装包附带加载器，未捆绑浏览器。开发和安装端均可直接使用示例中的静态文件，无需 Node.js。若使用前端框架，请自行构建并仅发布产物。

~~~powershell
uv run scripts/aurix_plugin.py validate examples/web-clock
uv run scripts/aurix_plugin.py pack examples/web-clock
uv run scripts/aurix_plugin.py pack examples/web-json
~~~

在插件管理页导入各自 dist 目录下的 .aurix 文件，核对权限和来源，启用后执行 /clock 或 /tree。也可以关联开发目录并在改动后重新加载。CLI 的 dev 命令不能呈现桌面窗口。参见[安装与回退](plugin-packaging.md)。

- [本地时钟](../examples/web-clock/plugin.json)省略 backend 和 methods。浏览器在本地更新时间。
- [JSON 树形编辑器](../examples/web-json/plugin.json)通过 inspect 方法让 Python 校验、格式化并报告节点数。可取消后重新执行。

## 清单

以下为带 Python 的最小示例。入口自动加入包，其他静态文件逐个列入 resources。

~~~json
{
  "id": "web-json",
  "version": "1.0.0",
  "name": "JSON 树形编辑器",
  "frontend": {
    "kind": "webview",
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
        "/tree"
      ],
      "match": {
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
| width、height、resizable | 均在 frontend 内。逻辑宽度 320–3840，默认 900。高度 240–2160，默认 600。默认允许调整大小 |
| frontend.methods | 最多 32 个不同的方法名，字母开头，最长 64 字节。非空时必须提供 Python 后端，名称对应入口模块的 METHODS |
| resources | 页面只可访问 ui/ 下声明的 js、css、png、jpg、jpeg、webp、ico。路径使用正斜线与 ASCII 字母、数字、点、下划线或连字符。不要使用隐藏路径、链接、其他 HTML 或目录通配。含入口合计最多 16 MiB |
| commands | 页面收到命令 ID 和最多 8 KiB 的查询文本。请设置 match.attachments.max 为 0，当前不传附件或活动窗口信息 |

## 页面接口

使用外部脚本，例如在 HTML 中加载同目录的 editor.js。宿主在顶层入口注入 window.aurix，提供只读的 command、query、methods。页面不需要导入 SDK 文件。以下调用配合示例的 [editor.py](../examples/web-json/editor.py) 使用。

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

同一插件重开会撤销旧会话。最多同时保留四个窗口，包含正在退出的窗口。禁用、重新加载、更新、回退、卸载和退出时撤销相关会话。窗口使用临时浏览资料，持久数据应由后端按插件数据约定管理。更新前保存编辑内容，回退只切换代码版本。

宿主只提供本包入口和已校验的内存资源，限制外部导航、内联脚本、弹窗、下载、网络请求、拖放和剪贴板。不要依赖浏览器缓存、远端 CDN 或本地文件 URL。前端没有读取凭据、配置或任意宿主方法的接口。后端只能返回允许页面看到的数据。已知密钥匹配无法识别编码或拆分后的泄露，Python 仍以当前用户权限运行。只安装可信插件。

如果无法打开页面，请检查插件日志、加载器和 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。排障时可在启动前设置环境变量 AURIX_DISABLE_WEBVIEW=1 并完全重启应用。此时扫描会报告 WebView 不兼容。移除变量并重启即可恢复。
