// C1-only WebView2 adapter. No public IPC endpoint or application profile.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;

class Lab : Form {
    const string Host = "json-editor.aurix.invalid";
    const string Page = "https://" + Host + "/index.html";
    static readonly string Root = AppDomain.CurrentDomain.BaseDirectory;
    static readonly string Mode = Environment.GetEnvironmentVariable("AURIX_C1_MODE");
    static readonly string Profile = Path.Combine(Root, "profiles", "json-editor", Guid.NewGuid().ToString("N"));
    readonly Button open = new Button { Text = "打开 JSON 编辑器", Dock = DockStyle.Fill };
    WebView2 view;
    Form panel;
    string session;
    TaskCompletionSource<bool> paint;
    bool closing;
    Action unsubscribe;
    int blocked, popups;
    readonly HashSet<int> browsers = new HashSet<int>();

    static void Log(string text) {
        File.AppendAllText(Path.Combine(Root,"report.txt"), text + Environment.NewLine, Encoding.UTF8);
    }
    static void Require(bool ok, string message) { if (!ok) throw new Exception(message); }
    [STAThread] static int Main() {
        Console.InputEncoding = Console.OutputEncoding = new UTF8Encoding(false);
        Application.EnableVisualStyles();
        using (var lab = new Lab()) Application.Run(lab);
        // Each run owns exactly this random profile. Wait for browser file locks.
        for (int n=0; Directory.Exists(Profile) && n<20; n++) {
            try { Directory.Delete(Profile, true); }
            catch (IOException) { System.Threading.Thread.Sleep(250); }
            catch (UnauthorizedAccessException) { System.Threading.Thread.Sleep(250); }
        }
        if (Directory.Exists(Profile)) { Log("profile cleanup pending"); Environment.ExitCode=1; }
        else Log("profile released");
        return Environment.ExitCode;
    }
    Lab() {
        Text = "AURIX · C1";
        Width = 320; Height = 125;
        Controls.Add(open);
        open.Click += async (s,e) => await Run();
        Shown += async (s,e) => {
            ReadReplies();
            if (Mode != "Manual") await Run();
        };
        FormClosing += (s,e) => { closing = true; Release(); };
    }
    async void ReadReplies() {
        while (!closing) {
            string line = await Task.Run(() => Console.ReadLine());
            if (line == null) { Close(); return; }
            if (session != null && view != null && line.Length <= 65536 && line.Contains("\"session\":\"" + session + "\""))
                view.CoreWebView2.PostWebMessageAsJson(line);
        }
    }
    void Release() {
        session = null;
        Console.WriteLine("close");
        if (paint != null) { paint.TrySetCanceled(); paint=null; }
        if (unsubscribe != null) { unsubscribe(); unsubscribe = null; }
        if (view != null) { view.Dispose(); view = null; }
        if (panel != null) { var old = panel; panel = null; old.Dispose(); }
    }
    void Configure(CoreWebView2 core) {
        var settings = core.Settings;
        settings.AreHostObjectsAllowed = settings.AreDefaultContextMenusEnabled = false;
        settings.AreDevToolsEnabled = settings.AreDefaultScriptDialogsEnabled = false;
        settings.IsGeneralAutofillEnabled = settings.IsPasswordAutosaveEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = false;
        core.SetVirtualHostNameToFolderMapping(Host, Path.Combine(Root,"ui"), CoreWebView2HostResourceAccessKind.Deny);
        core.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All);
        EventHandler<CoreWebView2WebResourceRequestedEventArgs> onWebResourceRequested = (s,e) => {
            var uri = e.Request.Uri;
            if (e.Request.Method != "GET" || !(uri == Page || uri == "https://" + Host + "/editor.js" || uri == "https://" + Host + "/style.css"))
                e.Response = core.Environment.CreateWebResourceResponse(null, 403, "Blocked", "");
        };
        bool initial = true;
        EventHandler<CoreWebView2NavigationStartingEventArgs> onNavigationStarting = (s,e) => {
            if (initial && e.Uri == Page && !e.IsRedirected) { initial = false; return; }
            e.Cancel = true; blocked++;
        };
        EventHandler<CoreWebView2NavigationStartingEventArgs> onFrameNavigationStarting = (s,e) => e.Cancel = true;
        EventHandler<CoreWebView2NewWindowRequestedEventArgs> onNewWindowRequested = (s,e) => { e.Handled = true; popups++; };
        EventHandler<CoreWebView2PermissionRequestedEventArgs> onPermissionRequested = (s,e) => e.State = CoreWebView2PermissionState.Deny;
        EventHandler<CoreWebView2DownloadStartingEventArgs> onDownloadStarting = (s,e) => e.Cancel = true;
        EventHandler<CoreWebView2LaunchingExternalUriSchemeEventArgs> onLaunchingExternalUriScheme = (s,e) => e.Cancel = true;
        EventHandler<CoreWebView2WebMessageReceivedEventArgs> onWebMessageReceived = (s,e) => {
            if (session == null || view == null || core != view.CoreWebView2 || e.Source != Page || core.Source != Page) return;
            var msg = e.WebMessageAsJson;
            if (msg == "\"paint\"") { paint.TrySetResult(true); return; }
            if (msg.Length > 65536 || !msg.StartsWith("{") || msg.Contains("\n") || msg.Contains("\r")) return;
            var line = "{\"source\":\"" + e.Source + "\",\"message\":" + msg + "}";
            if (Encoding.UTF8.GetByteCount(line) <= 65536) Console.WriteLine(line);
        };
        EventHandler<CoreWebView2NavigationCompletedEventArgs> onNavigationCompleted = (s,e) => {
            if (e.IsSuccess && core.Source == Page && session == null && view != null && view.CoreWebView2 == core) {
                session = Guid.NewGuid().ToString("N");
                Console.WriteLine("open " + session);
                view.Focus();
                core.PostWebMessageAsJson("{\"kind\":\"init\",\"session\":\"" + session + "\"}");
            }
        };
        unsubscribe = () => {
            core.WebResourceRequested -= onWebResourceRequested;
            core.NavigationStarting -= onNavigationStarting;
            core.FrameNavigationStarting -= onFrameNavigationStarting;
            core.NewWindowRequested -= onNewWindowRequested;
            core.PermissionRequested -= onPermissionRequested;
            core.DownloadStarting -= onDownloadStarting;
            core.LaunchingExternalUriScheme -= onLaunchingExternalUriScheme;
            core.WebMessageReceived -= onWebMessageReceived;
            core.NavigationCompleted -= onNavigationCompleted;
        };
        core.WebResourceRequested += onWebResourceRequested;
        core.NavigationStarting += onNavigationStarting;
        core.FrameNavigationStarting += onFrameNavigationStarting;
        core.NewWindowRequested += onNewWindowRequested;
        core.PermissionRequested += onPermissionRequested;
        core.DownloadStarting += onDownloadStarting;
        core.LaunchingExternalUriScheme += onLaunchingExternalUriScheme;
        core.WebMessageReceived += onWebMessageReceived;
        core.NavigationCompleted += onNavigationCompleted;
        core.Navigate(Page);
    }
    async Task OpenPanel() {
        paint = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        panel = new Form {Text="JSON 树形编辑器 · AURIX", Width=920, Height=640,
            MinimumSize=new System.Drawing.Size(640,400), StartPosition=FormStartPosition.CenterScreen};
        var current = view = new WebView2 { Dock=DockStyle.Fill, AllowExternalDrop=false };
        panel.Controls.Add(view);
        panel.FormClosed += (s,e) => Release();
        panel.Show(this);
        var env = await CoreWebView2Environment.CreateAsync(null, Profile);
        if (current != view) throw new OperationCanceledException();
        await current.EnsureCoreWebView2Async(env);
        if (current != view) throw new OperationCanceledException();
        Configure(current.CoreWebView2);
        var ready = paint.Task;
        Require(await Task.WhenAny(ready,Task.Delay(12000)) == ready,"首屏超时");
        await ready;
    }
    async Task WaitFor(string expr) {
        for (int i=0;i<160;i++) {
            if (await view.CoreWebView2.ExecuteScriptAsync(expr) == "true") return;
            await Task.Delay(50);
        }
        throw new Exception("页面断言失败 " + expr + " " + await view.CoreWebView2.ExecuteScriptAsync("[events,window.held,document.activeElement.id,document.hasFocus(),el('tree').textContent,source.value]"));
    }
    async Task Exercise() {
        var core = view.CoreWebView2;
        await WaitFor("document.hasFocus() && document.activeElement===source");
        Log("focus=true");
        await core.ExecuteScriptAsync(@"source.dispatchEvent(new CompositionEvent('compositionstart'));
            source.value='{\""输入\"":\""中文测试\""}'; source.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',ctrlKey:true}));
            window.held = !active; source.dispatchEvent(new CompositionEvent('compositionend'));
            source.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',ctrlKey:true}));");
        await WaitFor("held && events.join(',')==='progress,stream,result' && el('tree').textContent.includes('中文测试')");
        await core.ExecuteScriptAsync("inspect(true)");
        await WaitFor("events.length>=5 && events[4]==='stream'");
        await core.ExecuteScriptAsync("el('cancel').click()");
        await WaitFor("events.includes('cancelled') && !active");
        await core.ExecuteScriptAsync("inspect()");
        await WaitFor("events.filter(e=>e==='result').length===2");
        await core.ExecuteScriptAsync("window.copyBlocked=!source.dispatchEvent(new Event('copy',{bubbles:true,cancelable:true}));");
        await WaitFor("copyBlocked");
        int before = blocked, priorPopups = popups;
        await core.ExecuteScriptAsync("window.open('https://external.invalid/');location.href='https://external.invalid/'");
        await Task.Delay(250);
        Require(core.Source==Page && blocked>before && popups>priorPopups,"导航未拦截");
        Log("rpc=ok ime-synthetic=ok cancelled=ok navigation=blocked popup-events=" + popups);
    }
    double Sample(string phase, long elapsed) {
        if (view != null) foreach (var info in view.CoreWebView2.Environment.GetProcessInfos()) browsers.Add(info.ProcessId);
        long memory=0; double cpu=0; int count=0;
        int adapter;
        using (var current = Process.GetCurrentProcess()) adapter = current.Id;
        foreach (int id in browsers.Concat(new[]{adapter})) {
            try { using(var p=Process.GetProcessById(id)) {
                if(p.HasExited) continue;
                memory+=p.WorkingSet64; cpu+=p.TotalProcessorTime.TotalMilliseconds; count++;
            }} catch(ArgumentException) {} catch(InvalidOperationException) {}
        }
        Log(String.Format(System.Globalization.CultureInfo.InvariantCulture,"{0} host+web={1} wsMiB={2:F1} paintMs={3} cpuMs={4:F1}",phase,count,memory/1048576.0,elapsed,cpu));
        if (phase.StartsWith("closed")) Require(count==1,"浏览器进程没有退出");
        return cpu;
    }
    async Task Measure(string phase, long elapsed) {
        double start=Sample(phase,elapsed);
        var timer=Stopwatch.StartNew();
        await Task.Delay(1500);
        double end=Sample(phase+"-idle",elapsed);
        Log(phase+" single-core idle %=" + ((end-start)*100/timer.ElapsedMilliseconds).ToString("F2"));
    }
    static int HandleCount() {
        using (var current = Process.GetCurrentProcess()) return current.HandleCount;
    }
    async Task Run() {
        open.Enabled = false;
        try {
            if (Mode=="Auto") await Measure("before",0);
            for (int i=1;i<=(Mode=="Auto"?int.Parse(Environment.GetEnvironmentVariable("AURIX_C1_CYCLES")):1);i++) {
                var timer=Stopwatch.StartNew();
                string version=CoreWebView2Environment.GetAvailableBrowserVersionString(Mode=="Missing"?Path.Combine(Root,"absent"):null);
                if (String.IsNullOrEmpty(version)) throw new WebView2RuntimeNotFoundException();
                Require(Mode!="Missing","未触发缺失分支");
                Log("webview="+version);
                await OpenPanel();
                if (Mode=="Manual") return;
                long elapsed=timer.ElapsedMilliseconds;
                await Task.Delay(2500);
                await Measure("open"+i,elapsed);
                await Exercise();
                await view.CoreWebView2.ExecuteScriptAsync("inspect(true)");
                await WaitFor("active>0 && events[events.length-1]==='stream'");
                panel.Close();
                await Task.Delay(2500);
                Require(session==null && view==null,"会话仍活跃");
                await Measure("closed"+i,0);
                browsers.Clear();
                // Separate live objects from allocations waiting for the CLR's next collection.
                if (i % 4 == 0) {
                    GC.Collect();
                    await Task.Run(() => GC.WaitForPendingFinalizers());
                    GC.Collect();
                    Log("post-GC cycle="+i+" managed-bytes="+GC.GetTotalMemory(false)+" handles="+HandleCount());
                }
                Log("managed-bytes=" + GC.GetTotalMemory(false) + " handles=" + HandleCount());
            }
        } catch(Exception ex) {
            bool missing = ex is WebView2RuntimeNotFoundException || ex is FileNotFoundException;
            string note=missing ? "未找到 Microsoft Edge WebView2 Runtime，请安装运行时后重试。其他插件不受影响。" : ex.ToString();
            Log(note);
            if (Mode=="Manual" && !(ex is OperationCanceledException)) MessageBox.Show(note);
            if (Mode!="Manual" && !(Mode=="Missing" && missing)) Environment.ExitCode=1;
            Release();
        } finally {
            if (Mode!="Manual") Close();
            else if(panel==null) open.Enabled=true;
            else panel.FormClosed += (s,e) => open.Enabled=true;
        }
    }
}
