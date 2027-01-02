// Runs inside a test-only WebView with local scripts, no external fetches.
window.addEventListener('load', async () => {
    const report = text => chrome.webview.postMessage('c2-test:' + text);
    const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
    const check = (value, label) => { if (!value) throw Error(label); };
    const ui = aurix.ui;
    const mode = aurix.query;
    const host = document.querySelector('main');
    const shadow = () => document.querySelector('[data-aurix-overlay]')?.shadowRoot;
    async function waitFor(find) {
        for (let i = 0; i < 100; ++i) {
            const item = find();
            if (item) return item;
            await pause(25);
        }
        throw Error('not found: ' + find);
    }
    try {
        check(!aurix.toast.enabled && !aurix.toast.info('no grant'), 'desktop toast permission');
        const sheets = [...document.styleSheets].filter(s => s.href?.includes('/_aurix/'));
        check(sheets.length === ({default:2,minimal:1,custom:0,legacy:0})[mode], 'mode styles');
        const button = document.querySelector('#action');
        if (mode === 'default') {
            check(getComputedStyle(button).minHeight === '34px', 'control size');
            check(getComputedStyle(button).borderRadius === '8px', 'control radius');
        }
        const done = ui.busy(button);
        check(button.disabled, 'busy');
        done();
        check(!button.disabled, 'enabled');
        const input = document.querySelector('input');
        const field = ui.field(input, {clear:button,error:document.querySelector('output')});
        field.setError('错误');
        check(input.getAttribute('aria-invalid') === 'true', 'validation');
        button.click();
        check(!input.value, 'clear');
        field.dispose();
        // The initial theme can still be transitioning from the browser's native button color.
        const settledBackground = async () => {
            await Promise.all(button.getAnimations()
                .filter(animation => animation.transitionProperty === 'background-color')
                .map(animation => animation.finished));
            return getComputedStyle(button).backgroundColor;
        };
        const before = await settledBackground();
        document.body.style.display = 'flex';
        document.body.style.flexDirection = 'column';
        document.body.style.gap = '8px';
        const height = document.body.offsetHeight;
        button.focus();
        const answer = ui.dialog({title:'关闭',message:'<test>',actions:[
            {id:'cancel',label:'取消'}, {id:'discard',label:'放弃'}, {id:'save',label:'保存'}
        ]});
        const box = await waitFor(() => shadow()?.querySelector('dialog[open]'));
        check(document.body.offsetHeight === height, 'overlay changes layout');
        check(box.querySelector('p').textContent === '<test>', 'plain text');
        check(shadow().activeElement === box.querySelector('button'), 'safe default');
        shadow().activeElement.dispatchEvent(new KeyboardEvent('keydown', {key:'Tab',shiftKey:true,bubbles:true}));
        check(shadow().activeElement === box.querySelector('button:last-child'), 'focus wrap');
        box.querySelector('button:last-child').click();
        check(await answer === 'save' && document.activeElement === button, 'dialog focus');
        const escape = ui.confirm({title:'退出', danger:true});
        const dialog = await waitFor(() => shadow()?.querySelector('dialog[open]'));
        dialog.dispatchEvent(new Event('cancel', {cancelable:true}));
        check(!await escape, 'cancel');
        const controller = new AbortController();
        const abort = ui.confirm({title:'关闭',signal:controller.signal});
        controller.abort();
        check(!await abort, 'abort');
        const a = ui.loading.show('A'), b = ui.loading.show('B');
        await pause(20);
        a.hide();
        check(shadow().querySelectorAll('.busy').length === 1, 'loading isolation');
        b.hide();
        ui.toast('ok',{duration:30});
        await pause(100);
        check(!shadow().querySelector('.message'), 'toast expires');
        check(before === await settledBackground(), 'overlay leakage');
        let selected = 0;
        const list = document.querySelector('nav');
        const off = ui.tabs(list, {onSelect:()=> ++selected !== 1});
        list.lastElementChild.click();
        await pause(0);
        check(list.firstElementChild.tabIndex === 0, 'reject tab');
        list.firstElementChild.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight'}));
        await pause(0);
        check(list.lastElementChild.tabIndex === 0, 'keyboard tab');
        off();
        list.firstElementChild.click();
        check(selected === 2, 'dispose tab');
        if (window.Vue && window.React) {
            for (let round = 0; round < 2; ++round) {
                const tip = node => ui.tooltip(node, {text:mode,delay:0});
                const app = Vue.createApp({setup(){
                    const el = Vue.ref(null);
                    let release;
                    Vue.onMounted(() => { release = tip(el.value); });
                    Vue.onBeforeUnmount(() => release());
                    return () => Vue.h('button',{ref:el},'Vue');
                }});
                app.mount(host);
                host.firstChild.focus();
                await waitFor(() => shadow().querySelector('.tip'));
                app.unmount();
                check(!shadow().querySelector('.tip'), 'Vue cleanup');
                function Component(){
                    const ref = React.useRef(null);
                    React.useLayoutEffect(() => tip(ref.current), []);
                    return React.createElement('button',{ref},'React');
                }
                const root = ReactDOM.createRoot(host);
                ReactDOM.flushSync(() => root.render(React.createElement(Component)));
                host.firstChild.focus();
                await waitFor(() => shadow().querySelector('.tip'));
                root.unmount();
                check(!shadow().querySelector('.tip'), 'React cleanup');
            }
            report('frameworks:' + mode);
        }
        ui.dispose();
        report('ui:' + mode);
    } catch(error) { report('error:' + mode + ':' + error.message); }
});
