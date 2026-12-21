"""Generate instrumented copies only. The product build has no test message receiver."""
import json
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROBE = r"""
window.addEventListener('DOMContentLoaded', async () => {
    const report = text => chrome.webview.postMessage('c2-test:' + text);
    try {
        if (aurix.query !== '中文' || aurix.command !== 'open') throw Error('context');
        report('layout:' + innerWidth + 'x' + innerHeight);
        if (!getComputedStyle(document.documentElement).getPropertyValue('--aurix-bg')) throw Error('theme');
        window.addEventListener('aurix-theme', () => report('theme'));
        if (localStorage.getItem('marker')) throw Error('storage shared');
        localStorage.setItem('marker','private');
        if (typeof navigator.clipboard !== 'undefined') {
            const policy = document.featurePolicy;
            if (policy && (policy.allowsFeature('clipboard-write') || policy.allowsFeature('clipboard-read'))) throw Error('clipboard');
        }
        if (window.open('https://external.invalid/') !== null) throw Error('popup');
        if (await fetch('/plugin.json').then(() => true, () => false)) throw Error('fetch');
        if (!aurix.methods.length) {
            if (!document.querySelector('time').textContent) throw Error('clock');
            report('clock'); return;
        }
        for(let i=0; i<120 && !document.querySelector('details'); i++) await new Promise(r=>setTimeout(r,50));
        if(!document.querySelector('details')) throw Error('tree ' + document.querySelector('output').textContent);
        for (const [method,params] of [['secret',{}],['inspect',{text:'x'.repeat(65536)}]]) {
            if (await aurix.call(method,params).then(()=>true,()=>false)) throw Error('policy');
        }
        const controller = new AbortController();
        let progress = false;
        const aborted = await aurix.call('inspect',{text:'{}',slow:true},{signal:controller.signal,
            onProgress:()=>progress=true,onStream:()=>controller.abort()}).then(()=>false,e=>e.name==='AbortError');
        if (!aborted || !progress) throw Error('cancel');
        const result = await aurix.call('inspect',{text:'["中文"]',slow:false});
        if(result.nodes !== 2 || !result.text.includes('中文')) throw Error('result');
        report('VERSION');
    } catch (error) {report('error ' + error.message);}
});
"""


def build(out):
    out.mkdir(parents=True,exist_ok=True)
    for name, version, tag in [('web-clock','1.0.0','clock'),('web-json','1.0.0','json'),('web-json','2.0.0','update')]:
        folder = out / (name + '-' + version)
        shutil.copytree(ROOT / 'scripts/webview_lab/legacy' / name,folder,ignore=shutil.ignore_patterns('dist','__pycache__'))
        path = folder / 'plugin.json'
        doc = json.loads(path.read_bytes())
        doc['version'] = version
        path.write_text(json.dumps(doc),'utf8')
        with (folder / doc['resources'][1]).open('a',encoding='utf8') as stream:
            stream.write(PROBE.replace('VERSION',tag))
        subprocess.run(['uv','run',ROOT / 'scripts/aurix_plugin.py','pack',folder],check=True)
        shutil.copyfile(folder / 'dist' / (folder.name+'.aurix'),out / (folder.name+'.aurix'))


if __name__=='__main__':
    build(Path(sys.argv[1]))
