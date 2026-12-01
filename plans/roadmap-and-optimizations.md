# AURIX 功能演进与优化计划

> 基于当前代码库状态制定，按“低风险快赢 → 核心架构与体验跃升 → 生态与工具链扩展”分阶段推进。

---

## 目标与现状概览

AURIX 当前已具备以下核心能力：
- **三窗口无边框透明桌面形态**：顶部中央命令面板（`src/ui/palette.rs`）、左侧应用栏（`src/ui/dock.rs`）、右侧资源架与系统仪表盘（`src/ui/shelf.rs`），通过 `LayeredWindow`（`src/platform/layered_window.rs`）合成。
- **应用与系统入口搜索**：支持开始菜单快捷方式、UWP/打包应用、`ms-settings:` 设置页、系统工具与电源操作的全拼/首字母搜索（`src/platform/app_index.rs`）。
- **本地 Python 插件运行时**：支持命令清单匹配、响应式计算器（`plugins/calculator/main.py`）与火山引擎翻译（`plugins/translation/main.py`）。
- **截图与文字工具**：全局/命令触发截图、置顶贴图（`src/platform/capture/pin.rs`）、本地 Tesseract OCR（`src/platform/ocr.rs`）与截图翻译（`src/ui/capture_result.rs`）。

待解决的主要短板集中在：**功耗与阻塞细节**、**多显示器适配**、**单实例与配置中心缺失**、**Python 插件冷启动与交互协议受限**、**高频效率工具（剪贴板/贴图/截图增强）待补全**。

---

## Phase 1：基础稳定性与性能快赢（短期）

### 1.1 单实例保护与重复唤起
- **现状问题**：`src/platform.rs` 直接调用 `RegisterHotKey` 注册 `Alt+X`，用户重复启动第二个实例时会因快捷键占用直接弹窗报错退出。
- **实施内容**：
  - 在 `src/main.rs` / `src/platform.rs` 引入命名 Windows Mutex（如 `Local\AURIX_SingleInstance`）检测已有实例。
  - 若已有实例运行，通过自定义窗口消息或命名管道/事件唤醒主实例并退出新进程。
- **验收标准**：重复双击 `aurix.exe` 时不报错，并自动展开已有实例窗口。

### 1.2 多显示器与异构 DPI 适配
- **现状问题**：`src/platform.rs` 的 `work_area()` 使用 `SPI_GETWORKAREA` 与 `GetDpiForSystem()`，仅获取主显示器工作区；人在副屏工作时唤起面板仍会出现在主屏。
- **实施内容**：
  - 改为获取当前鼠标光标或前台活动窗口所在的显示器（`MonitorFromPoint` / `MonitorFromWindow` + `GetMonitorInfoW`），读取对应显示器工作区 `rcWork` 与 `GetDpiForMonitor`。
  - 每次 `change_visibility(true, ...)` 时刷新目标显示器区域并重新计算 `Layout::for_area`。
- **验收标准**：光标位于副屏时按 `Alt+X`，三个窗口均在副屏正确对齐并按该屏 DPI 正常缩放。

### 1.3 降低空转功耗与消除 UI 线程阻塞
- **现状问题**：
  - `src/main.rs` 在面板可见时每 `16ms` 持续触发重绘（`request_repaint_after(Duration::from_millis(16))`），导致 `LayeredWindow::paint` 以 60 FPS 持续执行 `gl.read_pixels` + `UpdateLayeredWindowIndirect`。
  - `src/ui/shelf.rs` 的 `file_kind_info()` 与 `paint_folder_card()` 每帧直接调用 `ShelfItem::exists()`（同步 `fs::metadata`），网络路径或休眠磁盘会导致 UI 卡顿。
  - `src/ui/palette/commands.rs` 与 `src/ui/capture_result.rs` 在 UI 线程同步生成大图缩略图。
- **实施内容**：
  - **动态帧率控制**：打开/收起动画与拖拽期间保持高帧率；静止展开状态下将微动画（Logo 浮动、Live 脉冲、频谱）降频至 15–20 FPS，或新增“节能/静态模式”开关跳过空转重绘。
  - **资源架路径存在性缓存**：将 `exists()` 检查移至后台线程（每次展开或每隔数秒批量刷新一次，状态缓存在 UI/Shelf 状态中），渲染阶段只读缓存。
  - **图片缩略图异步化**：将剪贴板贴图附件缩略图与超大截图预览缩放移入后台线程，完成后回调 `ctx.request_repaint()`。
- **验收标准**：面板静置展开时 CPU/GPU 占用显著下降；资源架固定离线 UNC 路径时不掉帧、不阻塞响应。

### 1.4 交互细节修复与代码清理
- **候选列表与图标加载**：
  - `src/ui/palette.rs` 超过 `VISIBLE_RESULTS = 4` 条时增加紧凑滚动条、鼠标滚轮切换选中项以及结果计数提示（如 `1 / 12`）。
  - 修复 `src/ui/palette/app_icons.rs` 中 `self.pending.is_some()` 时忽略新进入视野的图标请求的问题，支持队列追加或下一帧自动补发。
- **应用索引刷新节流**：`src/main.rs` 每次按 `Alt+X` 都会无条件 `app_index.refresh(ctx)`，增加刷新冷却窗口（如 30 秒内不重复全量遍历开始菜单与 `AppsFolder`），或接入目录变更监听。
- **文案与死代码**：
  - 统一 `src/ui/palette.rs` 中英文混排文案（如 `"↑ ↓  Navigate · Enter  Select"`、`"Esc  Collapse"`、`"Hide windows"`）。
  - 移除未被引用的原型文件 `src/ui/demo.rs`。

---

## Phase 2：核心架构升级与配置中心（中期）

### 2.1 Python 插件常驻 Worker 与生命周期管理
- **现状问题**：`src/plugins/python.rs` 每次调用插件都会冷启动 `python.exe`。对于 `trigger: "responsive"` 的计算器（120ms 防抖）及后续需要维护缓存的插件，冷启动开销过高。
- **实施内容**：
  - 改造 `python/xl_tools_runtime/__main__.py` 与 `src/plugins/python.rs`，支持长连接 stdin/stdout JSON Lines 多请求通信。
  - Rust 侧维护按插件 ID 复用的 Worker 进程池：保留 `ProcessJob`（`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`），支持单次请求超时/取消信号与异常崩溃自动重启，空闲超时（如 5 分钟无调用）自动回收。
  - 在 `src/plugins.rs` 增加运行期热重载能力（重新扫描 `plugins/` 清单并更新诊断日志）。
- **验收标准**：计算器连续输入时无需重复拉起 `python.exe`，响应延迟显著降低；单次任务超时或取消不会污染后续请求。

### 2.2 设置中心与 Dock 常驻应用绑定
- **现状问题**：`src/ui/dock.rs` 的 `draw_fixed_app_slot`（`FIXED_APP_ID`）目前为无动作占位；快捷键、窗口参数、API Key、开机自启均无法在应用内配置。
- **实施内容**：
  - 在 `src/storage.rs` 新增 `settings` 表，统一持久化用户配置。
  - 将 Dock 底部常驻 AURIX 图标绑定为**设置与工具中心窗口**（同时支持在命令面板搜索「设置 AURIX」/ `shezhi` 打开）：
    - **快捷键设置**：支持自定义主面板唤起快捷键（默认 `Alt+X`）与截图快捷键（默认 `Alt+Shift+X`），支持冲突检测与提示。
    - **外观与模块开关**：控制是否启用右侧资源架、系统监控仪表盘、节能动画模式、开机自启（当前用户注册表 `Run` 项或启动项）。
    - **插件与密钥管理**：列表展示已加载插件、状态与 `plugins.log` 错误诊断；提供图形化表单读写数据目录/程序目录下的 `.env`（如 `AURIX_VOLCENGINE_API_KEY`），保存后立即生效。
- **验收标准**：用户无需手改 `.env` 或重新打包，即可在界面完成快捷键修改、API Key 配置和插件状态排查。

### 2.3 搜索排序智能化（MRU + 别名）与多附件 UI
- **MRU 排序加权**：在 `aurix.db` 记录IndexedApp 与插件命令的最近使用时间与启动次数，在 `matching_apps`（`src/platform/app_index.rs`）与 `Palette::results`（`src/ui/palette.rs`）中结合文本匹配度与使用频次综合排序。
- **多附件交互打通**：`src/plugins.rs` 的 `AttachmentRule` 已支持 `min` / `max`，改造 `src/ui/palette/commands.rs` 与 `src/ui/palette.rs`，不再在 `attach()` 时强制 `self.attachments.clear()`，允许一次拖入多文件并在搜索框/附件区展示多枚 Chip（支持逐个移除），解锁批量文件处理插件。

---

## Phase 3：插件界面协议与效率工具生态（中长期）

### 3.1 落地通用声明式插件面板协议
- **参考依据**：`docs/plugin-development.md`
- **实施内容**：
  - 扩展 `src/plugins/python.rs` 与 `python/xl_tools_runtime/protocol.py`，在现有 `Progress` / `Result` / `Error` 之外增加 `View` / `Action` 消息类型。
  - 宿主提供标准化控件渲染（只读富文本/代码块、可编辑输入框、下拉选择框、图片预览、多按钮动作栏），同时支持从命令面板内**嵌入式功能面板**一键切换到**独立外嵌窗口**并保留表单与运行状态。
  - 将现有的 `src/ui/palette/translation.rs` 逐步收敛或对齐到同一套交互范式（并补充目标语种选择、翻译服务源切换）。

### 3.2 高频内置效率工具与上下文感知
- **剪贴板历史管理器**：
  - 监听系统剪贴板变更（`AddClipboardFormatListener`），将文本与图片缩略图/路径异步存入本地缓存与 SQLite（支持条数上限与敏感应用过滤）。
  - 在命令面板通过关键词（如 `clip` / `jqb` / `剪贴板`）或专用快捷键呼出搜索与回贴。
- **实用响应式插件集**：
  - 单位/进制/时间戳/编码编解码（Base64 / URL / JSON 格式化）/颜色值预览转换，复用 `trigger: "responsive"` 实现即输即得、回车复制。
  - 自定义网页搜索与快速指令模板（如 `gh <keyword>`、`bd <keyword>`）。
- **窗口切换与上下文附件**：
  - 枚举当前运行窗口实现快速切换，并打通 `src/plugins.rs` 中预留的 `Kind::Window` 与 `app_ids` 规则，支持基于当前前台应用的上下文命令。

### 3.3 截图、贴图与 OCR 工具链精进
- **截图选区工具栏与微调**（`src/platform/capture.rs`）：
  - 增加选区尺寸/坐标浮标、放大镜与取色（支持快捷键复制 HEX/RGB）。
  - 支持松开后拖动边框微调选区，并提供轻量标注（矩形、箭头、画笔、马赛克、文字）与底部快捷动作条（复制、贴图、OCR、翻译、保存）。
- **悬浮贴图增强**（`src/platform/capture/pin.rs`）：
  - 支持鼠标滚轮缩放贴图大小、滚轮+修饰键调节透明度、鼠标穿透开关。
  - 在右键菜单增加「识别文字 (OCR)」和「翻译」入口，直接复用 `CaptureResult` 面板。
- **OCR 后处理与多语种**（`src/platform/ocr.rs` & `src/ui/capture_result.rs`）：
  - 在识别结果面板增加“合并多余空格/换行”切换开关、可编辑文本框（支持手动修正识别错字后再触发翻译）以及 Tesseract 可用语言选择。

---

## 四、推荐执行追踪清单

- [ ] **Phase 1.1**：单实例保护与唤醒机制
- [ ] **Phase 1.2**：多显示器工作区与 Per-Monitor DPI 定位
- [ ] **Phase 1.3**：静止降频渲染 + `ShelfItem::exists` 异步缓存 + 缩略图异步化
- [ ] **Phase 1.4**：候选列表滚动/计数器、`AppIcons` 队列修复、索引节流、文案统一与清理 `demo.rs`
- [ ] **Phase 2.1**：Python 常驻 Worker 池与插件热重载
- [ ] **Phase 2.2**：SQLite `settings` 表 + Dock 常驻设置中心（快捷键、外观、开机自启、`.env` 管理）
- [ ] **Phase 2.3**：MRU 使用频次排序 + 多附件 UI 支持
- [ ] **Phase 3.1**：通用嵌入式/外嵌插件界面协议（落地 `docs/plugin-development.md`）
- [ ] **Phase 3.2**：剪贴板历史 + 常用转换/搜索插件 + 窗口切换/上下文感知
- [ ] **Phase 3.3**：截图微调与标注 + 贴图缩放/透明度/联动 OCR + OCR 文本编辑与排版优化
