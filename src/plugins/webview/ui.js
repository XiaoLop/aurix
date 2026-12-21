// Included inside the SDK closure. A page gets its own bindings and overlay root.
function createUI() {
    const disposers = new Set();
    let root, layer, stack, modal, serial = 0;
    function track(cleanup) {
        function dispose() {
            if (disposers.delete(dispose)) cleanup();
        }
        disposers.add(dispose);
        return dispose;
    }
    function dispose() {
        for (const fn of [...disposers]) fn();
    }
    function element(tag, text, className) {
        const node = document.createElement(tag);
        if (text != null) node.textContent = text;
        if (className) node.className = className;
        return node;
    }
    function overlay() {
        if (layer && root.host.isConnected) return layer;
        const host = element('div');
        host.dataset.aurixOverlay = '';
        // Avoid adding an implicit grid row or an extra flex gap to the plugin body.
        host.style.display = 'contents';
        root = host.attachShadow({mode:'open'});
        stack = element('div', null, 'stack');
        root.append(stack);
        document.body.append(host);
        layer = stylesheet(root, 'overlay').then(ok => {
            if (!ok) styleError();
            return ok;
        });
        return layer;
    }
    function dialog({title, message, actions, signal} = {}) {
        if (modal || signal?.aborted || !Array.isArray(actions) || !actions.some(a => a?.id === 'cancel') ||
            actions.some(a => !a || !a.id || !a.label)) return Promise.resolve('cancel');
        return new Promise(resolve => {
            const previous = document.activeElement;
            const box = element('dialog');
            const heading = element('h2', title);
            heading.id = 'aurix-heading';
            box.setAttribute('aria-labelledby', heading.id);
            const footer = element('footer');
            const body = element('p', message);
            body.id = 'aurix-description';
            box.setAttribute('aria-describedby', body.id);
            box.append(heading, body, footer);
            let result = 'cancel';
            const cancel = track(() => {
                signal?.removeEventListener('abort', cancel);
                if (box.open) box.close();
                box.remove();
                modal = null;
                const target = previous?.isConnected && previous !== document.body ? previous :
                    document.querySelector('main button:enabled, input:enabled, textarea:enabled');
                target?.focus({preventScroll:true});
                resolve(result);
            });
            modal = cancel;
            signal?.addEventListener('abort', cancel, {once:true});
            box.addEventListener('cancel', event => { event.preventDefault(); cancel(); });
            box.addEventListener('close', cancel);
            // Keep Tab inside this modal even when the controller can hand focus to the caption.
            box.addEventListener('keydown', event => {
                if (event.key !== 'Tab') return;
                const first = footer.firstElementChild, last = footer.lastElementChild;
                if (event.target === (event.shiftKey ? first : last)) {
                    event.preventDefault();
                    (event.shiftKey ? last : first).focus();
                }
            });
            for (const {id, label, tone} of actions) {
                const button = element('button', label, tone);
                button.type = 'button';
                if (id === 'cancel') button.autofocus = true;
                button.onclick = () => { result = id; cancel(); };
                footer.append(button);
            }
            overlay().then(ok => {
                if (modal !== cancel) return;
                if (!ok) return cancel();
                root.append(box);
                box.showModal();
            }).catch(cancel);
        });
    }
    async function confirm(options = {}) {
        return await dialog({...options, actions:[
            {id:'cancel',label:options.cancelLabel || '取消'},
            {id:'ok',label:options.confirmLabel || '确定',tone:options.danger ? 'danger' : 'primary'}
        ]}) === 'ok';
    }
    function message(text, {type, duration, signal} = {}) {
        const busy = type === 'loading', error = type === 'error';
        const node = element('div', null, busy ? 'message busy' : 'message');
        node.setAttribute('role', error ? 'alert' : 'status');
        node.append(element('span', text));
        let timer;
        const hide = track(() => {
            clearTimeout(timer);
            signal?.removeEventListener('abort', hide);
            node.remove();
        });
        if (signal?.aborted) hide();
        else signal?.addEventListener('abort', hide, {once:true});
        if (!busy) {
            const close = element('button', '关闭');
            close.onclick = hide;
            node.append(close);
        }
        overlay().then(ok => {
            if (!ok) return hide();
            if (!disposers.has(hide)) return;
            stack.append(node);
            if (!busy && !error) timer = setTimeout(hide, duration ?? 3000);
        });
        return {hide, close:hide};
    }
    function tooltip(node, {text, delay = 400}) {
        const events = new AbortController();
        const tip = element('div', text, 'tip');
        tip.setAttribute('role', 'tooltip');
        const previous = node.getAttribute('aria-description');
        node.setAttribute('aria-description', text);
        let timer, token = 0;
        function hide() { ++token; clearTimeout(timer); tip.remove(); }
        function show() {
            hide();
            const ticket = token;
            timer = setTimeout(async () => {
                if (!await overlay() || ticket !== token || !node.isConnected) return;
                root.append(tip);
                const r = node.getBoundingClientRect();
                tip.style.left = Math.max(8, Math.min(r.left, innerWidth - tip.offsetWidth - 8)) + 'px';
                tip.style.top = Math.max(8, r.bottom + tip.offsetHeight + 14 < innerHeight ?
                    r.bottom + 6 : r.top - tip.offsetHeight - 6) + 'px';
            }, delay);
        }
        const opts = {signal:events.signal};
        for (const name of ['pointerenter','focus']) node.addEventListener(name, show, opts);
        for (const name of ['pointerleave','blur']) node.addEventListener(name, hide, opts);
        window.addEventListener('keydown', e => { if (e.key === 'Escape') hide(); }, opts);
        window.addEventListener('scroll', hide, {...opts,capture:true});
        window.addEventListener('resize', hide, opts);
        return track(() => {
            events.abort(); hide();
            if (previous == null) node.removeAttribute('aria-description');
            else node.setAttribute('aria-description', previous);
        });
    }
    function tabs(list, {onSelect} = {}) {
        const items = [...list.querySelectorAll('[role=tab]')];
        const events = new AbortController();
        list.setAttribute('role', 'tablist');
        let selected, waiting = false;
        function select(next) {
            selected = next;
            for (const item of items) {
                item.tabIndex = item === next ? 0 : -1;
                item.setAttribute('aria-selected', String(item === next));
                const panel = document.getElementById(item.getAttribute('aria-controls'));
                if (panel) panel.hidden = panel.id !== next?.getAttribute('aria-controls');
            }
        }
        const enabled = el => !el.disabled && el.getAttribute('aria-disabled') !== 'true';
        select(items.find(i => enabled(i) && i.getAttribute('aria-selected') === 'true') || items.find(enabled));
        async function attempt(item) {
            if (waiting || !enabled(item)) return;
            waiting = true;
            let accepted = false;
            try { accepted = await onSelect?.(item, events.signal) !== false; }
            catch { if (!events.signal.aborted) message('切换失败', {type:'error'}); }
            finally { waiting = false; }
            if (events.signal.aborted) return;
            if (accepted) select(item);
            selected?.focus();
        }
        const opts = {signal:events.signal};
        for (const item of items) {
            item.addEventListener('click', () => attempt(item), opts);
            item.addEventListener('keydown', e => {
                const valid = items.filter(enabled), index = valid.indexOf(item);
                const key = {ArrowLeft:index-1,ArrowRight:index+1,Home:0,End:valid.length-1}[e.key];
                if (key == null || !valid.length) return;
                e.preventDefault();
                attempt(valid[(key+valid.length)%valid.length]);
            }, opts);
        }
        return track(() => events.abort());
    }
    function field(input, {clear, error, onClear} = {}) {
        const events = new AbortController();
        const previous = input.getAttribute('aria-describedby');
        const invalid = input.getAttribute('aria-invalid');
        if (error) {
            error.id ||= 'aurix-error-' + ++serial;
            input.setAttribute('aria-describedby', [previous,error.id].filter(Boolean).join(' '));
        }
        clear?.addEventListener('click', () => {
            if (input.disabled || input.readOnly) return;
            if (onClear) onClear();
            else {
                input.value = '';
                input.dispatchEvent(new Event('input', {bubbles:true}));
            }
            input.focus();
        }, {signal:events.signal});
        return {
            setError(text) {
                input.setAttribute('aria-invalid', String(!!text));
                if (error) { error.textContent = text; error.hidden = !text; }
            },
            dispose:track(() => {
                events.abort();
                if (invalid == null) input.removeAttribute('aria-invalid');
                else input.setAttribute('aria-invalid', invalid);
                if (previous == null) input.removeAttribute('aria-describedby');
                else input.setAttribute('aria-describedby', previous);
            })
        };
    }
    function busy(button) {
        const disabled = button.disabled;
        button.disabled = true;
        button.setAttribute('aria-busy','true');
        return track(() => { button.disabled = disabled; button.removeAttribute('aria-busy'); });
    }
    return Object.freeze({dialog, confirm, toast:message, tooltip, tabs, field, busy, dispose,
        loading:Object.freeze({show:(text, options) => message(text, {...options,type:'loading'})})});
}
