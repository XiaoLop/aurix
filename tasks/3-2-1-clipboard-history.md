# 3.2.1 剪贴板历史搜索与回贴

来源见 [原路线图 3.2 高频内置效率工具与上下文感知](../plans/roadmap-and-optimizations.md#32-高频内置效率工具与上下文感知)。

## 目标

在本地保存可检索的文本和图片剪贴板历史，并支持快速回贴。

## 实施范围

- 使用 `AddClipboardFormatListener` 监听变更，将文本和图片缩略图或路径异步保存至本地缓存与 SQLite。
- 支持历史条数上限和敏感应用过滤。
- 在命令面板通过关键词（如 `clip`、`jqb`、`剪贴板`）或专用快捷键打开历史搜索和回贴。

## 验收标准

- [ ] 复制文本与图片后，可从历史找到并回贴相应条目。
- [ ] 超过历史上限时按规则清理，来自配置为敏感的应用的内容不会入库。

## 使用与集成

- 输入 `clip`、`jqb` 或 `剪贴板` 后用空格附加搜索词。默认快捷键为 `Alt+Shift+V`。选择条目后，面板会尝试回贴到唤起前的窗口。Windows 拒绝切换或发送按键时，可从系统剪贴板手动粘贴。
- 历史保存在 AURIX 数据目录的 `clipboard-history.db`。图片以原尺寸 PNG 和缩略图在同一个 SQLite 事务中保存。每次新增和启动时保留最新条目，超限时从最旧条目开始清理。纯文本上限为 64 KiB，图片上限为 16777216 像素。一次更新同时提供文本和图片时优先保存非空文本。
- 可在同一目录创建 `clipboard-history.json`，例如 `{"limit":100,"sensitiveApps":["KeePass.exe","C:/Tools/PrivateEditor.exe"]}`。重启后读取，`limit` 默认为 100、最高 1000，设为 0 时清空并停止记录。应用名和完整路径忽略大小写。显式提供 `sensitiveApps` 会替换默认列表（1Password、Bitwarden、KeePass、KeePassXC）。来源不明或标记为排除历史的内容会被跳过。
- 宿主通过 `Hotkey::start_clipboard_history` 创建监听与存储服务，把 `WM_CLIPBOARDUPDATE` 委托给 `ClipboardUpdates::changed`，并在自己的更新循环中消费历史快照和回贴结果。统一快捷键注册时，接上打开历史的动作，并在唤起前记录 `WindowTarget`。统一设置时，用设置中心的持久化值向剪贴板服务提供保留上限及敏感应用列表。当前分支从 JSON 在启动时加载。
- 合成自动化测试验证了关键字、最旧条目淘汰、敏感可执行文件名与完整路径过滤、重启持久化以及文字和原图恢复。当前环境的 `CreateWindowStationW` 返回拒绝访问，实际来源窗口归属、快捷键和跨应用回贴待在隔离 Windows 会话验证。
