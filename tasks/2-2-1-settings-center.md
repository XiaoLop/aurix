# 2.2.1 设置持久化与设置中心入口

来源见 [原路线图 2.2 设置中心与 Dock 常驻应用绑定](../plans/roadmap-and-optimizations.md#22-设置中心与-dock-常驻应用绑定)。

## 目标

为应用内配置提供统一的持久化和打开入口。

## 实施范围

- 在 `src/storage.rs` 新增 SQLite `settings` 表，在已有 `aurix.db` 上补建表并为缺少的设置使用默认值。
- 将 `src/ui/dock.rs` 中 `draw_fixed_app_slot` 对应的底部 AURIX 图标绑定到设置与工具中心窗口。
- 在命令面板加入「设置 AURIX」和 `shezhi` 搜索入口，打开同一窗口。

## 验收标准

- [ ] Dock 图标和两种搜索词均能打开设置与工具中心。
- [ ] 新建与既有数据库均能使用设置表，已保存的设置在重启后可读取。
