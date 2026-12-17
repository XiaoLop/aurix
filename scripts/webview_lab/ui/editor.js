'use strict';
const el = id => document.getElementById(id);
const bridge = window.chrome.webview;
const source = el('source');
let session, seq = 0, active = 0, composing = false, snapshot;
const events = [];
function node(key, value) {
    const branch = value !== null && typeof value === 'object';
    const row = document.createElement(branch ? 'details' : 'div');
    if (branch) {
        const title = document.createElement('summary');
        title.textContent = key + '  ' + (Array.isArray(value) ? '[]' : '{}') + '  ' + Object.keys(value).length;
        row.append(title);
        row.open = true;
        for (const [k, v] of Object.entries(value)) row.append(node(k, v));
    } else row.textContent = key + ': ' + JSON.stringify(value);
    return row;
}
function finish(text) {
    active = 0;
    el('cancel').disabled = true;
    el('format').disabled = false;
    el('status').textContent = text;
}
function inspect(slow = false) {
    if (!session || active || composing) return;
    snapshot = source.value;
    if (new TextEncoder().encode(snapshot).length > 32768) return finish('输入超过 32 KiB');
    const request = {session, id: ++seq, method: 'inspect', params: {text: snapshot, slow}};
    if (new TextEncoder().encode(JSON.stringify(request)).length > 64000) return finish('消息过大');
    active = seq;
    el('format').disabled = true;
    el('cancel').disabled = false;
    el('status').textContent = '处理中…';
    bridge.postMessage(request);
}
bridge.addEventListener('message', ({data}) => {
    if (data.kind === 'init' && !session) {
        session = data.session;
        source.focus();
        requestAnimationFrame(() => requestAnimationFrame(() => bridge.postMessage('paint')));
        return;
    }
    if (!active || data.session !== session || data.id !== active) return;
    const {kind, data: value} = data;
    events.push(kind);
    if (events.length > 64) events.shift();
    if (kind === 'progress') el('status').textContent = value;
    if (kind === 'stream') el('status').textContent = '已读取 ' + value.nodes + ' 个节点';
    if (kind === 'cancelled') finish('已取消');
    if (kind === 'error') finish(value);
    if (kind === 'result') {
        if (source.value !== snapshot || composing) return finish('内容已变动，请重新格式化');
        source.value = value.text;
        el('tree').replaceChildren(node('$', JSON.parse(value.text)));
        finish(value.nodes + ' 个节点');
    }
});
source.addEventListener('compositionstart', () => { composing = true; });
source.addEventListener('compositionend', () => { composing = false; });
source.onkeydown = e => {
    if (e.ctrlKey && e.key === 'Enter' && !e.isComposing && !composing) {
        e.preventDefault();
        inspect();
    }
};
el('format').onclick = () => inspect();
el('cancel').onclick = () => { if (active) bridge.postMessage({session, id: active, method: 'cancel'}); };
for (const event of ['copy','cut','paste','drop','dragover']) document.addEventListener(event, e => e.preventDefault());
