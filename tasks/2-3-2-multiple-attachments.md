# 2.3.2 命令面板多附件交互

来源见 [原路线图 2.3 搜索排序智能化（MRU + 别名）与多附件 UI](../plans/roadmap-and-optimizations.md#23-搜索排序智能化mru--别名与多附件-ui)。

## 目标

支持批量拖入文件，按插件附件规则选择可执行命令。

## 依赖与关联

与 [1.3.3 附件与截图缩略图异步生成](1-3-3-async-thumbnails.md) 衔接图片附件预览。

## 实施范围

- 调整 `src/ui/palette/commands.rs` 和 `src/ui/palette.rs`，取消 `attach()` 中强制清空 `self.attachments` 的行为，支持一次拖入多个文件。
- 在搜索框或附件区显示多枚可单独移除的附件 Chip，并沿用 `src/plugins.rs` 中 `AttachmentRule` 的 `min`、`max` 限制。

## 验收标准

- [ ] 一次拖入多个文件后，附件均显示在界面上，移除其中一个时其余附件继续保留。
- [ ] 满足数量限制时可将全部附件交给批量插件，超出限制时按规则处理。
