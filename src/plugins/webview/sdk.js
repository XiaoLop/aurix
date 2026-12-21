(() => {
    'use strict';
    const init = __AURIX_INIT__;
    const bridge = window.chrome.webview;
    const methods = Object.freeze(init.methods);
    let sequence = 0, active = null;
    let current = init, handler = null, subscribed = false, lastDelivery = init.deliveryId;
    function acknowledge(id, method) {
        bridge.postMessage({session:init.session, id, method});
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
        while (active) await new Promise(resolve => { active.finished = resolve; });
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
        while (active) await new Promise(resolve => { active.finished = resolve; });
        current = next;
        acknowledge(next.deliveryId, '$accept');
        window.dispatchEvent(new CustomEvent('aurix-command', {detail:next}));
    }
    const light = {
        bg: '#f4f6fa', surface: '#ffffff', field: '#ffffff', button: '#edf0f4',
        hover: '#e3e8ef', selected: '#d9f3e9', text: '#182130', muted: '#536478',
        accent: '#006d59', 'on-accent': '#ffffff', border: '#dce2ea',
        error: '#b3263c', warning: '#875200',
    };
    let darkMode = init.dark;
    function theme(dark) {
        darkMode = dark;
        const root = document.documentElement;
        if (!root) return;
        root.dataset.aurixTheme = dark ? 'dark' : 'light';
        root.style.colorScheme = root.dataset.aurixTheme;
        const colors = dark ? init.theme.dark : light;
        for (const [key, value] of Object.entries({...init.theme.metrics, ...colors})) {
            root.style.setProperty('--aurix-' + key, value);
        }
        window.dispatchEvent(new CustomEvent('aurix-theme', {detail:root.dataset.aurixTheme}));
    }
    function cancel() {
        if (active) bridge.postMessage({session:init.session,id:active.id,method:'$cancel'});
    }
    function call(method, params = null, {signal,onProgress,onStream} = {}) {
        return new Promise((resolve,reject) => {
            if (signal?.aborted) throw new DOMException('已取消','AbortError');
            if (active || !methods.includes(method)) throw new Error('方法未开放或已有任务');
            const id = ++sequence;
            const request = JSON.stringify({session:init.session,id,method,params});
            if (new TextEncoder().encode(request).length > 65536) throw new Error('请求超过 64 KiB');
            signal?.addEventListener('abort',cancel,{once:true});
            active = {id,resolve,reject,onProgress,onStream,signal};
            try { bridge.postMessage(JSON.parse(request)); }
            catch (e) { active=null; signal?.removeEventListener('abort',cancel); reject(e); }
        });
    }
    bridge.addEventListener('message', ({data}) => {
        if (data.session !== init.session) return;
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
        pending.finished?.();
    });
    const api = init.windowId ? {
        call, cancel, methods, onCommand, windowId:init.windowId, instanceId:init.instanceId,
        get route() { return current.route; },
        get command() { return current.command; },
        get query() { return current.query; },
    } : {call,cancel,methods,command:init.command,query:init.query};
    Object.defineProperty(window,'aurix',{value:Object.freeze(api)});
    for (const type of ['copy','cut','paste','drop','dragover']) {
        document.addEventListener(type, e => e.preventDefault(),true);
    }
    document.addEventListener('DOMContentLoaded', () => {
        theme(darkMode);
        bridge.postMessage('ready');
    }, {once:true});
})();
