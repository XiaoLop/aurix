'use strict';
const title = document.querySelector('h1');
const input = document.querySelector('textarea');
const statusLine = document.querySelector('output');
const apply = document.querySelector('#apply');
const choice = document.querySelector('#choice');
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
    statusLine.textContent = '新命令带有文本，要替换当前内容吗？';
    choice.hidden = false;
    return new Promise(resolve => {
        choice.onclick = event => {
            if (event.target.tagName !== 'BUTTON') return;
            choice.hidden = true;
            choice.onclick = null;
            statusLine.textContent = '已保留当前内容';
            resolve(event.target.id === 'replace');
        };
    });
}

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
    const [name, action, transform] = page;
    title.textContent = name;
    apply.hidden = !transform;
    apply.textContent = action || '';
    apply.onclick = () => {
        try {
            input.value = transform(input.value);
            statusLine.textContent = '已完成' + action;
        } catch {
            statusLine.textContent = '无法转换，请检查输入格式。';
        }
    };
    statusLine.textContent = '内容仅保留在本窗口，关闭后清除。';
    input.focus();
    return true;
}

render(aurix).then(() => aurix.onCommand(render));
