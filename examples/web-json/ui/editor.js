'use strict';
const el = id => document.getElementById(id);
const source = el('source');
let busy = false, composing = false;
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
async function inspect() {
    if (busy || composing) return;
    const text = source.value;
    busy = true;
    const done = aurix.ui.busy(el('format'));
    el('cancel').disabled = false;
    try {
        const result = await aurix.call('inspect', {text,slow:false}, {
            onProgress: message => el('status').textContent = message,
            onStream: data => el('status').textContent = '已读取 ' + data.nodes + ' 个节点'
        });
        if (source.value !== text || composing) throw new Error('内容已修改，请重新格式化');
        el('tree').replaceChildren(node('$', JSON.parse(result.text)));
        source.value = result.text;
        el('status').textContent = result.nodes + ' 个节点';
    } catch (error) {
        el('status').textContent = error.message;
    } finally {
        done();
        busy = false;
        el('cancel').disabled = true;
    }
}
source.addEventListener('compositionstart', () => { composing = true; });
source.addEventListener('compositionend', () => { composing = false; });
source.onkeydown = e => {
    if (e.ctrlKey && e.key === 'Enter' && !e.isComposing && !composing) {
        e.preventDefault();
        inspect();
    }
};
el('format').onclick = inspect;
el('cancel').onclick = aurix.cancel;
if (aurix.query) source.value = aurix.query;
source.focus();
inspect();
