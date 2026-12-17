# B3 插件独立依赖验收

2026-12-17，Windows x64。B2 基线 `066ee81`。开发版与隔离发布布局的自动化验收通过。使用方法和锁文件示例见[打包指南](../docs/plugin-packaging.md#离线依赖与调试)。

## 实现与边界

- 开发者提供精确版本及 SHA-256。仅 CLI 的 `pack --download` 可按锁从 PyPI 补包。宿主没有下载、解析新版本、调用 pip 或执行安装脚本的步骤。
- 导入时 Rust 先校验归档及锁文件对应摘要，确认页列出 Wheel。确认后在插件 ID 锁内复核版本文件，再通过隔离解释器检查标签、Requires-Python、Requires-Dist、路径与展开限制。校验器只读取元数据和文件，安装辅助库 packaging 25.0 与许可证在发布版 python/installer 下，Worker 不加载此目录。
- 依赖放在 `plugin-runtime/<id>/<version>/<cache-tag>-<platform>/`。临时目录完成后才发布，准备失败时安装事务保留旧指针。启动时根据实际解释器选择目录并比对包内文件，完整缓存不重复落盘。进程内复用要求路径、包摘要和目录指纹一致。解释器升级后重新检查，不兼容时尝试恢复上一版，无可用版本时显示异常项。
- Worker 禁用 site 和当前工作目录自动注入。标准库和宿主 SDK 优先，其次是入口所在目录、当前插件依赖。版本回退同时切换代码和依赖，淘汰版本、卸载及失败清理沿用 B2 日志。业务数据不会随回退还原。

## 结果

| 项目 | 结果 |
| --- | --- |
| cargo test --workspace --release --locked | 153 + 2 + 5 通过，30 项默认忽略 |
| 单独运行默认忽略项 | 22 项扩展回归及 1 项 B3 集成通过。余下 2 项 A0 基准和 5 项桌面或 OCR 项未重跑 |
| Python unittest、CLI、Schema | 9 项、14 项通过，9 个正例接受，21 个反例拒绝 |
| 双 Worker | b3-one 和 b3-two 同时调用 shared_demo，分别得到 1.0 和 2.0。Worker 均未发现 pip 或辅助库 packaging，SDK 与 json 未被同名插件文件遮蔽 |
| 失败与恢复 | 缺 Wheel、缺传递依赖、摘要错误均拒绝，旧版本仍可运行。篡改缓存后扫描修复，升级得到 3.0，回退得到 1.0，卸载第一项后第二项仍返回 2.0 |
| 受控下载 | 真实 packaging 25.0 补包、打包和 dev 调试返回 25.0。超时、错误域名及摘要错误用模拟响应覆盖 |
| 本机扩展 | 下载并打包 MarkupSafe 3.0.3 的 cp314-cp314-win_amd64 Wheel。内置解释器通过辅助模块准备后从私有目录加载 _speedups.pyd，将小于号转义为 `&lt;`。另用合成标签检查 cp312 到 cp314 和 ARM64 不兼容 |
| Windows 发布 | packaged 测试和应用 Release 构建成功。复用经 SHA-256 校验的 B2 嵌入式 Python 存档及暂存 OCR 文件，重新生成运行时，Inno Setup 6 编译成功。测试程序未打入安装器 |

## 复现关键场景

先按开发指南准备 Rust 环境和项目 .venv。以下目录为新建测试目录，测试会卸载其中的虚构插件。不要指向日常数据。

```powershell
$env:AURIX_B3_FIXTURES = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
$env:AURIX_DATA_DIR = Join-Path $env:TEMP ("B3 中文 " + [guid]::NewGuid())
uv run --no-project --with packaging==25.0 --with jsonschema==4.26.0 --with semver==3.0.4 --with pydantic-core==2.50.5 python scripts/b3_fixtures.py $env:AURIX_B3_FIXTURES
cargo test --release --locked b3_offline_workers -- --ignored
uv run scripts/test_plugin_cli.py
```

发布布局测试使用 `cargo test --release --features packaged --locked --no-run` 输出的测试程序，复制到临时 payload 根目录。新建独立进程，传入相同归档目录和新的未创建数据路径，仅保留 Windows 系统与临时目录变量，PATH 仅含 System32，移除解释器覆盖及 PYTHONPATH。执行 `test-b3.exe b3_offline_workers --ignored`。内置 Python 3.14.10 实测通过。开发版使用 Python 3.12.10。

## 发布前补测与回退

没有物理断网、运行正式安装器、跨宿主版本原地升级或测试大量大型原生依赖。离线验证采用完整本地包和无系统 pip 的隔离执行路径。仍需干净 Windows 用户下的安装、更新和交互验收。未提供签名或沙箱，仅允许可信来源。带依赖开发目录使用 CLI 调试或打包导入。

单个插件可回退到兼容的上一版。若回退宿主到 B2，先停止新增导入，保留版本文件、依赖目录、指针、设置和业务数据的备份。B2 无法识别带 requirements 的清单，避免直接用旧宿主扫描唯一的数据副本。
