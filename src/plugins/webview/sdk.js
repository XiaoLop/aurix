(() => {
    'use strict';
    const init = __AURIX_INIT__;
    const bridge = window.chrome.webview;
    // __AURIX_COMPONENTS__
    const ui = createUI();
    function stylesheet(parent, name) {
        return new Promise(resolve => {
            const link = document.createElement('link');
            link.rel = 'stylesheet';
            link.href = '/_aurix/v1/' + name + '.css';
            const done = ok => {
                clearTimeout(timer);
                link.onload = link.onerror = null;
                if (!ok) link.remove();
                resolve(ok);
            };
            const timer = setTimeout(() => done(false), 3000);
            link.onload = () => done(true);
            link.onerror = () => done(false);
            parent.prepend(link);
        });
    }
    function styleError() {
        if (document.querySelector('[data-aurix-style-error]')) return;
        const warning = document.createElement('div');
        warning.dataset.aurixStyleError = '';
        warning.setAttribute('role', 'alert');
        const close = document.createElement('button');
        close.textContent = '关闭';
        close.onclick = () => warning.remove();
        warning.append('部分界面样式未能加载。', close);
        document.body.prepend(warning);
    }
    function boot() {
        if (!document.head) return;
        observer.disconnect();
        theme(darkMode, false);
        const names = init.style === 'default' ? ['controls','base'] :
            init.style === 'minimal' ? ['base'] : [];
        styles = Promise.all(names.map(name => stylesheet(document.head, name)));
    }
    const methods = Object.freeze(init.methods);
    let sequence = 0, active = null;
    let current = init, handler = null, subscribed = false, lastDelivery = init.deliveryId;
    function acknowledge(id, method) {
        bridge.postMessage({session:init.session, id, method});
    }
    let beforeClose = null, closing = null;
    function onBeforeClose(callback) {
        if (typeof callback !== 'function' || beforeClose) throw Error('需要唯一的关闭处理器');
        beforeClose = callback;
        acknowledge(1, '$watchClose');
        return () => {
            if (beforeClose !== callback) return;
            beforeClose = null;
            acknowledge(1, '$unwatchClose');
        };
    }
    async function requestClose(id, reason) {
        if (closing) return;
        const controller = new AbortController();
        const signal = controller.signal;
        closing = {id,controller};
        try {
            while (active && !signal.aborted) await active.finished;
            if (signal.aborted) return;
            const permit = beforeClose ? await beforeClose({reason, signal}) : true;
            while (active && !signal.aborted) await active.finished;
            if (!signal.aborted) acknowledge(id, permit === true ? '$allowClose' : '$keepOpen');
        } catch {
            if (!signal.aborted) {
                acknowledge(id,'$closeError');
                ui.toast('关闭失败，已保留当前内容', {type:'error'});
            }
        } finally {
            if (closing?.id === id) closing = null;
        }
    }
    function onCommand(callback) {
        if (typeof callback !== 'function' || handler) throw Error('需要唯一的命令处理器');
        handler = callback;
        if (!subscribed) {
            subscribed = true;
            acknowledge(init.deliveryId, '$ready');
        }
        return () => { if (handler === callback) handler = null; };
    }
    async function deliver(next) {
        if (!init.windowId || next.instanceId !== init.instanceId || next.windowId !== init.windowId ||
            !Number.isSafeInteger(next.deliveryId) || next.deliveryId <= lastDelivery) return;
        lastDelivery = next.deliveryId;
        // An RPC may have crossed this delivery in transit. Keep its original context
        // until its terminal response, including any save requested by the handler.
        while (active) await active.finished;
        let result;
        try {
            result = await handler(Object.freeze(next));
        } catch {
            acknowledge(next.deliveryId, '$failed');
            return;
        }
        if (result !== true) {
            acknowledge(next.deliveryId, result === false ? '$reject' : '$failed');
            return;
        }
        while (active) await active.finished;
        current = next;
        acknowledge(next.deliveryId, '$accept');
        window.dispatchEvent(new CustomEvent('aurix-command', {detail:next}));
    }
    let darkMode = init.dark;
    function theme(dark, notify = true) {
        darkMode = dark;
        const root = document.documentElement;
        if (!root) return;
        root.dataset.aurixTheme = dark ? 'dark' : 'light';
        root.style.colorScheme = root.dataset.aurixTheme;
        const colors = dark ? init.theme.dark : init.theme.light;
        for (const [key, value] of Object.entries({...init.theme.metrics, ...colors})) {
            root.style.setProperty('--aurix-' + key, value);
        }
        if (notify) window.dispatchEvent(new CustomEvent('aurix-theme', {detail:root.dataset.aurixTheme}));
    }
    function cancel() {
        if (active) bridge.postMessage({session:init.session,id:active.id,method:'$cancel'});
    }

    // The existing ui.toast stays inside this page. Desktop feedback goes to the host.
    function desktopToast(kind, title, detail = null) {
        if (!init.canToast || typeof title !== 'string' || !title.trim() || [...title].length > 80 ||
            (detail !== null && (typeof detail !== 'string' || [...detail].length > 160)) ||
            /[\x00-\x1f\x7f-\x9f]/.test(title + (detail ?? ''))) return false;
        bridge.postMessage({session:init.session, id:++sequence, method:'$toast', params:{kind,title,detail}});
        return true;
    }
    const toast = Object.freeze({
        enabled: init.canToast === true,
        success: (title, detail) => desktopToast('success', title, detail),
        info: (title, detail) => desktopToast('info', title, detail),
        warning: (title, detail) => desktopToast('warning', title, detail),
        error: (title, detail) => desktopToast('error', title, detail),
        color: (title, value) => desktopToast('color', title, value),
    });
    function call(method, params = null, {signal,onProgress,onStream} = {}) {
        return new Promise((resolve,reject) => {
            if (signal?.aborted) throw new DOMException('已取消','AbortError');
            if (active || !methods.includes(method)) throw new Error('方法未开放或已有任务');
            const id = ++sequence;
            const request = JSON.stringify({session:init.session,id,method,params});
            if (new TextEncoder().encode(request).length > 65536) throw new Error('请求超过 64 KiB');
            signal?.addEventListener('abort',cancel,{once:true});
            let finish;
            const finished = new Promise(done => { finish = done; });
            active = {id,resolve,reject,onProgress,onStream,signal,finished,finish};
            try { bridge.postMessage(JSON.parse(request)); }
            catch (e) { active=null; signal?.removeEventListener('abort',cancel); reject(e); }
        });
    }
    bridge.addEventListener('message', ({data}) => {
        if (data.session !== init.session) return;
        if (data.kind === 'beforeClose') return void requestClose(data.id,data.data.reason);
        if (data.kind === 'abortClose') {
            if (closing?.id === data.id) { closing.controller.abort(); closing = null; }
            return;
        }
        if (data.kind === 'theme') return theme(data.data);
        if (data.kind === 'command') return void deliver(data.data);
        if (!active || data.id !== active.id) return;
        if (data.kind === 'progress') return active.onProgress?.(data.data);
        if (data.kind === 'stream') return active.onStream?.(data.data);
        const pending = active;
        active = null;
        pending.signal?.removeEventListener('abort',cancel);
        if (data.kind === 'result') pending.resolve(data.data);
        else pending.reject(data.kind === 'cancelled' ? new DOMException('已取消','AbortError') : new Error(data.data));
        pending.finish();
    });
    const api = init.windowId ? {
        call, cancel, methods, onCommand, windowId:init.windowId, instanceId:init.instanceId,
        get route() { return current.route; },
        get command() { return current.command; },
        get query() { return current.query; },
    } : {call,cancel,methods,command:init.command,query:init.query};
    Object.assign(api, {onBeforeClose, ui, toast});
    Object.defineProperty(window,'aurix',{value:Object.freeze(api)});
    for (const type of ['copy','cut','paste','drop','dragover']) {
        document.addEventListener(type, e => e.preventDefault(),true);
    }
    let styles;
    const observer = new MutationObserver(boot);
    observer.observe(document, {childList:true,subtree:true});
    boot();
    document.addEventListener('DOMContentLoaded', async () => {
        theme(darkMode);
        bridge.postMessage('ready');
        if (!styles) boot();
        if (styles && !(await styles).every(Boolean)) styleError();
        bridge.postMessage('styled');
        acknowledge(1, '$mounted');
    }, {once:true});
})();
