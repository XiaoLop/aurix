'use strict';
const title = document.querySelector('h1');
const input = document.querySelector('textarea');
const statusLine = document.querySelector('output');
const apply = document.querySelector('#apply');
const clear = document.querySelector('#clear');
const tabs = document.querySelector('nav');
const editor = document.querySelector('main');
aurix.ui.field(input, {clear});
aurix.ui.tooltip(clear, {text:'清空当前文本'});
aurix.onBeforeClose(({signal}) => !input.value || aurix.ui.confirm({
    title:'关闭窗口？', message:'本窗口的文本尚未保存，关闭后会丢失。',
    confirmLabel:'放弃并关闭', cancelLabel:'继续编辑', danger:true, signal
}));
const routes = new Map([
    ['/json/format', ['JSON 格式化', '格式化', text => JSON.stringify(JSON.parse(text), null, 2)]],
    ['/json/compress', ['JSON 压缩', '压缩', text => JSON.stringify(JSON.parse(text))]],
    ['/base64', ['Base64 编码', '编码', text => {
        let bytes = '';
        for (const byte of new TextEncoder().encode(text)) bytes += String.fromCharCode(byte);
        return btoa(bytes);
    }]],
    ['/editor', ['临时文本']],
]);

function confirmReplacement() {
    return aurix.ui.confirm({
        title:'替换当前内容？', message:'新命令包含文本，替换后原内容会丢失。',
        confirmLabel:'替换内容', cancelLabel:'保留当前内容', danger:true
    });
}

function selectTool(route) {
    const [name, action, transform] = routes.get(route);
    title.textContent = name;
    apply.hidden = !transform;
    apply.textContent = title.hidden ? '执行' : action || '';
    apply.onclick = !transform ? null : () => {
        try {
            input.value = transform(input.value);
            statusLine.textContent = '已完成' + action;
            aurix.ui.toast(statusLine.textContent);
        } catch {
            statusLine.textContent = '无法转换，请检查输入格式。';
        }
    };
    statusLine.textContent = '内容仅保留在本窗口，关闭后清除。';
}

let detachTabs;
async function render({route, query}) {
    query = query.replace(/^\/(?:format|compact|encode|note)(?:\s+|$)/i, '');
    const page = routes.get(route);
    if (!page) {
        statusLine.textContent = '无法打开此功能，请检查插件版本。';
        return false;
    }
    // An empty query changes the tool without replacing the text.
    if (query && input.value && query !== input.value && !await confirmReplacement()) return false;
    if (query) input.value = query;
    if (aurix.windowId === 'json') {
        title.hidden = true;
        tabs.hidden = false;
        detachTabs?.();
        editor.setAttribute('role', 'tabpanel');
        for (const tab of tabs.children) {
            const selected = tab.dataset.route === route;
            tab.setAttribute('aria-selected', String(selected));
            if (selected) editor.setAttribute('aria-labelledby', tab.id);
        }
        detachTabs = aurix.ui.tabs(tabs, {onSelect(tab) {
            editor.setAttribute('aria-labelledby', tab.id);
            selectTool(tab.dataset.route);
        }});
    }
    selectTool(route);
    input.focus();
    return true;
}

render(aurix).then(() => aurix.onCommand(render));
