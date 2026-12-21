const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
document.getElementById('zone').textContent = zone;
function render() {
    const now = new Date();
    document.querySelector('time').textContent = now.toLocaleTimeString('zh-CN', {hour12:false});
    document.getElementById('date').textContent = now.toLocaleDateString('zh-CN', {dateStyle:'full'});
}
render();
setInterval(render, 1000);
