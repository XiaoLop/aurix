# WebView 插件窗口与内置组件

新建 WebView 插件后，先用原生 HTML 写页面。宿主提供标题栏、主题、基础控件和可选的 JavaScript 交互，无需另外安装 UI 包。参考[文本工具箱](../examples/web-tools/ui/app.js)与[JSON 树形编辑器](../examples/web-json/ui/editor.js)。

## 从清单开始

```json
{
  "frontend": {
    "kind": "webview",
    "entry": "ui/index.html",
    "mode": "detached",
    "style": "default"
  }
}
```

这是清单片段，完整字段见[插件开发说明](plugin-webview.md#清单)。在插件级声明一次，所有窗口共用同一配置。只有 WebView 支持此字段。

| frontend.style | 页面自动加载的内容 | 适用场景 |
| --- | --- | --- |
| 省略 | 仅原有宿主变量、主题事件 | 旧包无需重打 |
| `default` | 基础排版、焦点、滚动条、表单和布局类 | 新建的两个 WebView 模板 |
| `minimal` | 基础排版、背景、焦点和滚动条 | 已有独立控件库 |
| `custom` | 仅宿主变量、主题事件 | 完全自绘的内容区 |

所有模式都可显式调用 `aurix.ui`。弹窗、消息和悬浮提示第一次使用时在单独的 Shadow DOM 内加载浮层样式。无论什么模式，调用前都不会扫描或改写业务控件。保留路径 `/_aurix/v1/` 由宿主管理，插件资源仍放在 `ui/` 下。样式加载失败时页面显示可关闭的警告，无法显示的确认框按取消处理。

标题栏独立于页面。拖动空白区域移动窗口，双击切换最大化和还原。`resizable: false` 时只保留最小化和关闭。Tab 和 Shift+Tab 可在内容区和窗口按钮间移动。原生圆角、阴影和贴靠表现取决于系统。页面的 `100vh` 即可用内容高度。清单尺寸指整窗的逻辑尺寸，旧包会在工作区允许时补偿标题栏高度。

## 编写业务页面

将下列内容放在 `ui/index.html` 的 body 中。将业务脚本列入 `resources`，并使用带 `defer` 的本地外部脚本。

```html
<main class="aurix-page">
  <section class="aurix-card">
    <h1>文本处理</h1>
    <label for="text">输入内容</label>
    <input id="text">
    <output id="error" class="aurix-error" hidden></output>
    <label for="mode">处理方式</label>
    <select id="mode"><option>格式化</option><option>压缩</option></select>
  </section>
  <div class="aurix-table">
    <table>
      <thead><tr><th scope="col">项目</th><th scope="col">结果</th></tr></thead>
      <tbody><tr><td>状态</td><td>等待输入</td></tr></tbody>
    </table>
  </div>
  <div class="aurix-actions">
    <button id="clear">清空</button>
    <button id="run" class="primary">处理</button>
  </div>
</main>
```

`default` 下普通按钮使用次要样式，主操作用 `.primary` 或 `.aurix-primary`，破坏性操作用 `.aurix-danger`。工具栏与状态栏可用 `.aurix-toolbar`、`.aurix-status`。用 `.aurix-table` 包裹原生 table，让宽表格可横向滚动。表头、排序、分页和数据由插件负责。下拉框直接用带 label 的 select。业务 CSS 优先于内置的低优先级样式层。颜色和尺寸见[主题变量](plugin-webview.md#主题与样式)。

```js
const input = document.querySelector('#text');
const run = document.querySelector('#run');
const field = aurix.ui.field(input, {
    clear: document.querySelector('#clear'),
    error: document.querySelector('#error')
});
const unbind = aurix.ui.tooltip(run, {text: '处理当前输入', delay: 400});
run.onclick = async () => {
    field.setError(input.value.trim() ? '' : '请先输入内容');
    if (!input.value.trim()) return;
    const done = aurix.ui.busy(run);
    const task = aurix.ui.loading.show('正在处理…');
    try {
        await processText(input.value, document.querySelector('#mode').value); // 插件自己的业务函数
        aurix.ui.toast('处理完成');
    } catch {
        aurix.ui.toast('处理失败，请检查输入', {type: 'error'});
    } finally {
        task.hide();
        done();
    }
};
// 页面卸载时调用 unbind() 和 field.dispose()
```

| 接口 | 用法 |
| --- | --- |
| `field(input, {clear, error, onClear})` | 可选清空按钮和错误节点，返回 `setError(text)`、`dispose()`。默认清空后发送 input 事件，受控输入框用 onClear 更新框架状态。 |
| `busy(button)` | 禁用按钮并标记忙碌，返回恢复函数。一次任务调用一次，结束时恢复原有禁用状态。 |
| `tabs(list, {onSelect})` | 子按钮有 `role="tab"`、`aria-controls` 和初始 `aria-selected`。配套内容使用对应 ID 和 `role="tabpanel"`。方向键、Home、End 可切换。回调接收按钮和 AbortSignal，返回 false 或抛错会保留原标签。 |
| `confirm({title, message, confirmLabel, cancelLabel, danger, signal})` | 返回布尔 Promise。取消、Esc、中止或已有弹窗时返回 false。 |
| `dialog({title, message, actions, signal})` | 返回所选 ID 或 `cancel`。操作项包含 id、label，可选 tone 为 primary 或 danger。提供一个明确的 cancel 选项。 |
| `toast(text, {type, duration, signal})` | 成功提示默认约 3 秒，duration 的单位为毫秒。error 类型保留到手动关闭。返回句柄支持 close()。 |
| `loading.show(text, {signal})` | 显示当前窗口的非阻塞等待提示，每个句柄的 hide() 只关闭自己的提示。插件负责取消任务。 |
| `tooltip(element, {text, delay})` | 悬停或聚焦后显示。离开、失焦、滚动或按 Esc 隐藏。返回解除绑定函数。 |

`aurix.ui.toast()` 仅在当前窗口显示。需要在窗口关闭后继续显示反馈时，可声明并获授 `notification` 权限，调用 [桌面 Toast](plugins.md#桌面-toast)，例如 `aurix.toast.success("导出完成", "报告.pdf")`。该接口不占用后端 RPC。

## 单入口与框架集成

每个实例有独立的 JS 环境。仅在路由真正切换时卸载旧组件。共享工具条可以保持挂载，按需使用各自的解除函数。整个页面由一个路由独占时，可在卸载时调用 `aurix.ui.dispose()` 清理该窗口全部交互绑定、弹窗和计时器。命令与关闭订阅分别退订。主题切换无需重载页面。

```js
// 原生 JS。由插件实现 switchPage，拒绝覆盖草稿时返回 false。
const detach = aurix.ui.tabs(document.querySelector('nav'), {
    onSelect: (button, signal) => switchPage(button.dataset.route, signal)
});
// 卸载时调用 detach()
```

```js
// Vue 3 setup，按钮使用 ref="button"
const button = ref(null);
let cleanup;
onMounted(() => { cleanup = aurix.ui.tooltip(button.value, {text: '保存草稿'}); });
onBeforeUnmount(() => cleanup?.());
```

```js
// React 函数组件，按钮使用 ref={button}
const button = useRef(null);
useEffect(() => aurix.ui.tooltip(button.current, {text: '保存草稿'}), []);
```

框架由插件自行打包，使用本地构建产物与预编译模板。按[内存路由约定](plugin-webview.md#多窗口和内存路由)处理命令。页面内标签切换不修改宿主持有的命令身份。

## 关闭前保护草稿

`aurix.onBeforeClose(handler)` 在每个窗口最多注册一个处理器，返回退订函数。没有订阅时直接关闭。处理器接收 `{reason, signal}`，仅返回或异步解析为 `true` 才允许关闭。返回 false、抛错、保存失败或超时都会保留窗口。保存依赖插件自己的持久化能力。

```js
const unsubscribe = aurix.onBeforeClose(async ({reason, signal}) => {
    if (!dirty) return true;
    const action = await aurix.ui.dialog({
        title: reason === 'replace' ? '重新打开前保存？' : '关闭前保存？',
        message: '放弃后当前修改将丢失。',
        actions: [
            {id: 'cancel', label: '继续编辑'},
            {id: 'discard', label: '不保存', tone: 'danger'},
            {id: 'save', label: '保存并关闭', tone: 'primary'}
        ],
        signal
    });
    if (action === 'discard') return true;
    if (action !== 'save' || signal.aborted) return false;
    const snapshot = editor.value;
    await aurix.call('save', {text: snapshot}, {signal});
    return !signal.aborted && editor.value === snapshot;
});
```

示例假设插件已有 dirty 状态、editor 和已获授权的 Python 方法 save。保存失败应抛错，业务返回值表示失败时请显式返回 false。纯临时文本可采用[文本工具箱](../examples/web-tools/ui/app.js)的「继续编辑 / 放弃并关闭」。

- 标题栏、Alt+F4、系统菜单及页面请求走 `close`。未声明 windows 的旧式窗口被新命令替换时走 `replace`。普通单实例复用仍由 `onCommand` 决定。
- 同一窗口合并重复关闭，暂停新投递，先处理已发出的命令确认与后端任务。取消后恢复队列。替换获准后先释放旧实例，再核对命令和权限，保留原名额。新实例启动失败时旧窗口无法恢复。
- 等待上限为 60 秒，包含等待在途任务的时间。超时后宿主询问是否强制关闭，默认保留窗口。迟到许可无效。中止信号无法撤销已经完成的写入，避免盲目重试。
- 禁用、更新、卸载、退出和进程故障可能直接回收窗口。重要数据需要主动保存。

## 迁移和降级

旧插件可继续省略 style，无需重新打包。使用新组件时先在开发目录中启用 default，删掉重复的基础样式，保留布局和业务颜色。检查固定窗口及最小宽度，再提高插件版本打包。旧宿主会拒绝新字段，降级前应恢复兼容插件包。当前开发版本与部分旧构建的版本号相同，分发时应注明需要具有窗口组件支持的构建。

移除 `frontend.style` 会停用自动加载的页面样式，宿主标题栏仍然保留。若要在旧宿主上运行，还要恢复使用原有 SDK 接口和自带样式的插件版本。
