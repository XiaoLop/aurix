# 目录结构与运行数据

```text
xl-tools/
├── Cargo.toml、Cargo.lock       Rust 依赖和版本锁定
├── pyproject.toml、uv.lock      Python 项目、插件依赖和版本锁定
├── Makefile                     Windows 开发启动和安装包构建入口
├── src/
│   ├── main.rs                  应用状态、窗口生命周期和操作分发
│   ├── catalog.rs               左侧固定应用的数据、顺序和持久化
│   ├── shelf.rs                 右侧固定资料的数据、顺序和持久化
│   ├── search.rs                共享拼音转换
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
│       └── widgets.rs            共用图标、绘制和交互组件
├── plugins/
│   ├── pdf-tools/               PDF 文本提取插件
│   └── image-tools/             图片尺寸插件
├── python/                     Python 桥接运行包和消息协议
├── packaging/windows.iss       Windows 安装程序配置
├── scripts/package_windows.py   Windows 发布构建与随附 Python 的准备
├── docs/                       当前实现和使用说明
└── plans/                      各模块的设计计划
```

窗口事件由 `src/main.rs` 分发。中央面板将 Windows 应用索引、系统入口和符合匹配规则的插件命令汇入候选列表。选中的应用或系统入口交由 Windows 启动，选中的插件命令通过 Python 子进程执行。左侧应用栏和右侧资源架在各自的窗口中管理并打开固定项。

| 位置或变量 | 用途 |
| --- | --- |
| `XL_TOOLS_DATA_DIR` | 指定可写的数据目录，适用于开发和直接运行 |
| `.xl-tools/` | `make dev` 默认使用的仓库内数据目录 |
| `%LOCALAPPDATA%\XL Tools\` | 直接运行程序时的默认数据目录 |
| `apps.json` | 数据目录下的固定应用和排序记录 |
| `shelf.json` | 数据目录下的固定文件、文件夹和排序记录 |
| `plugins.log` | 数据目录下的插件清单加载错误日志 |
| `.venv\Scripts\python.exe` | uv 同步的开发环境中的默认插件解释器 |
| `%LOCALAPPDATA%\Programs\XL Tools\` | 安装版默认目录，包含程序、随附的 `python\` 和 `plugins\` |
| `target/package/` | `make package` 生成的 Windows 安装包目录 |
| `XL_TOOLS_PYTHON` | 覆盖插件解释器路径 |

更多操作见[窗口与操作](windows.md)，插件清单及入口约定见[本地命令插件](plugins.md)。
