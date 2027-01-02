# 目录结构与运行数据

界面开发从 [UI 开发规范](ui-design.md) 开始。共享主题在 [theme.rs](../crates/aurix-plugin-sdk/src/theme.rs)，宿主表单在 [style.rs](../src/ui/settings/style.rs)，窗口外壳在 [chrome.rs](../src/ui/chrome.rs)。

```text
aurix/
├── Cargo.toml、Cargo.lock       Rust 依赖和版本锁定
├── pyproject.toml、uv.lock      Python 项目、插件依赖和版本锁定
├── Makefile                     Windows 开发启动和安装包构建入口
├── src/
│   ├── main.rs                  应用状态、窗口生命周期和操作分发
│   ├── catalog.rs               左侧固定应用的数据、顺序和持久化
│   ├── shelf.rs                 右侧固定资料的数据、顺序和持久化
│   ├── storage.rs               SQLite 数据库和事务读写
│   ├── storage/search_usage.rs  应用关键词偏好、插件特征偏好与置顶记录
│   ├── search.rs                共享拼音转换
│   ├── search/features.rs       本地输入特征识别
│   ├── search/ranking.rs        候选分档和第三方匹配上限
│   ├── platform.rs              Windows 平台入口
│   ├── platform/
│   │   ├── app_drop.rs          Windows 文件拖放
│   │   ├── app_index.rs         开始菜单和打包应用索引、搜索与启动
│   │   ├── windows_entries.rs   Windows 设置及管理工具入口
│   │   └── shell.rs             Windows Shell 启动与图标提取
│   ├── plugins.rs               插件清单加载和命令匹配
│   ├── plugins/                 Python 子进程管理和插件测试
│   └── ui/
│       ├── mod.rs               UI 模块和窗口间操作类型
│       ├── palette.rs           顶部命令面板、查询、附件和候选
│       ├── palette/             插件执行状态和应用图标加载
│       ├── dock.rs              左侧应用栏
│       ├── shelf.rs             右侧资源架
│       ├── settings.rs          设置中心、外观与快捷键
│       ├── settings/            插件设置和诊断界面
│       ├── capture.rs           截图交互
│       ├── capture_result.rs    OCR 和截图翻译结果
│       └── widgets.rs            共用图标、绘制和交互组件
├── plugins/
│   ├── calculator/              计算器插件
│   ├── qrcode/                  二维码插件
│   ├── translation/             翻译插件
│   └── utilities/               转换工具插件
├── python/                     Python 桥接运行包和消息协议
├── packaging/windows.iss       Windows 安装程序配置
├── scripts/package_windows.py   Windows 发布构建与随附 Python 的准备
└── docs/                       当前实现和使用说明
```

窗口事件由 `src/main.rs` 分发。中央面板将 Windows 应用索引、系统入口、文件和符合匹配规则的插件命令汇入候选列表。选中的应用或系统入口交由 Windows 启动。插件命令可通过 Python 子进程、原生界面或 WebView 执行。左侧应用栏和右侧资源架在各自的窗口中管理并打开固定项。

| 位置或变量 | 用途 |
| --- | --- |
| `AURIX_DATA_DIR` | 指定可写的数据目录，适用于开发和直接运行 |
| `.aurix/` | `make dev` 默认使用的仓库内数据目录 |
| `%LOCALAPPDATA%\AURIX\` | 直接运行程序时的默认数据目录 |
| `aurix.db` | SQLite 数据库，保存固定应用与资料、排序、设置和搜索使用记录 |
| `plugins.log` | 数据目录下的插件诊断日志 |
| `.venv\Scripts\python.exe` | uv 同步的开发环境中的默认插件解释器 |
| `%LOCALAPPDATA%\Programs\AURIX\` | 安装版默认目录，包含程序、随附的 `python\` 和 `plugins\` |
| `%LOCALAPPDATA%\AURIX\packages\` | `make package` 生成的 Windows 安装包目录 |
| `AURIX_PYTHON` | 覆盖插件解释器路径 |

从 XL Tools 升级时，AURIX 会优先使用已有的 AURIX 数据库。尚无新库时，它会继续读取和写入原来的 `xl-tools.db`，包括开发目录 `.xl-tools/` 和默认目录 `%LOCALAPPDATA%\XL Tools\` 中的数据库。已有的 `XL_TOOLS_*` 环境变量仍然有效，同名设置以 `AURIX_*` 为先。插件可继续导入 `xl_tools_runtime.protocol`。

创建 SQLite 数据库时，左侧应用栏包含默认应用和分隔线，右侧资源架为空。

更多操作见[窗口与操作](windows.md)，插件清单及入口约定见[本地命令插件](plugins.md)。
