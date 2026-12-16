# B1 包规范与开发工具验收

2026-12-16 · Windows x64 · Rust GNU Release · [路线图](plugin-system-v3-roadmap.md) · [使用与包格式](../docs/plugin-packaging.md)

## 结论

三项改造完成，自动化验收通过。命令模板、声明式表单模板和四个公开 Python 示例均可打包。应用内导入、更新、卸载留给 B2。现有开发目录关联和授权流程保持可用。

| 场景 | 结果和证据 |
| --- | --- |
| 开发工具 | 在独立临时目录按指南运行 Windows 命令。`create hello-world` 生成 0.1.0，`dev --trust` 返回 HELLO。`pack --dry-run` 未创建 dist，正式生成后 `validate` 成功。表单模板返回 view 事件 |
| 复现 | 同一示例两次打包，整包 SHA-256 和 PowerShell `Get-FileHash` 均为 `9c1b1851805ac6febecbb37a0a0ae7ea86948814d58ef5e3d83b00c40fc812aa`。另在两个独立目录改变文件修改时间后分别生成归档，逐字节相等 |
| 宿主兼容 | `b1_generated_package_loads_like_its_source_directory` 在含中文和空格的路径分别生成命令和表单，先直接加载源码，再打包、校验、解包，Rust 加载所得清单及入口与源码一致 |
| 文件选择 | 验证自动纳入入口与图标、本地模块和中文资源、未声明文件排除、原始清单字节不变、逐文件摘要一致。开发目录生成 dist 不改变指纹，修改资源会改变指纹 |
| 失败场景 | 缺入口或图标、重复 ID 和 JSON 键、无效版本和正则、路径越界、设备名、硬链接、Unicode 与大小写重名、凭据名、缓存、额外成员、篡改与截断均被拒绝。同版本冲突保留旧包。通过缩小阈值触发数量及大小上限 |
| 执行边界 | 带写标记副作用的合成入口在校验、未授权 dev 和打包时没有运行。拒绝第三方导入、依赖声明及 WebView，检查静态可见的动态导入。未使用实际用户凭据 |

## 复验

使用 [GNU 配置脚本](../scripts/rust-gnu-env.ps1) 和临时数据目录，在排除 `.env` 和 Python 缓存的源码副本中运行 Rust 回归。首次专项测试中 uv 无法写入用户缓存锁，改用可写临时目录作为 `UV_CACHE_DIR` 后，单项和完整专项均通过。没有修改全局权限。

| 命令 | 结果 |
| --- | --- |
| `cargo build --release --locked` | 工作树构建通过 |
| `cargo test --workspace --release --locked` | 主程序 151、SDK 2、翻译 5 项通过，默认跳过 27 项 |
| `cargo test --release --locked -- --ignored plugins:: ui::palette:: a4_capture --skip a0_ --test-threads=1` | 20 项通过，含真实 Worker、配置隔离、禁用持久化和打包往返 |
| `python -B -m unittest discover -s python/tests` | 仓库虚拟环境 9 项通过 |
| `uv run scripts/test_plugin_cli.py -v` | 10 组通过，含全部共享无效清单 |
| `uv run --no-project --with jsonschema python scripts/check_plugin_schema.py` | 9 份有效和 21 份无效清单符合预期 |
| `uv run --no-project --with ruff ruff check scripts/aurix_plugin.py scripts/plugin_cli scripts/test_plugin_cli.py` | 通过 |

## 性能与未覆盖项

使用全新的数据目录执行 `cargo test --release a0_registry_and_preview_timings -- --ignored --nocapture` 和 `pwsh -NoProfile -File scripts/benchmark_palette.ps1 -Samples 20`。20 轮独立进程完成，Worker 在宿主退出后 5 秒内退出。测试针对四插件和计算器预览，未测大型包的内存峰值。

| 指标 | B1 P50 | B1 P95 |
| --- | ---: | ---: |
| 启动到可搜索，ms | 72.52 | 89.62 |
| 首帧，ms | 55.17 | 69.36 |
| 冷预览，ms | 258.41 | 271.03 |
| 热预览，ms | 122.44 | 123.16 |
| 空闲工作集，MiB | 30.71 | 30.81 |
| 扫描到匹配，ms | 5.22 | 6.31 |

- 本轮没有执行 `make dev` 桌面手测或干净 Windows 安装。默认跳过的测试中仍有 5 项依赖真实桌面、外部程序或 OCR 资源。测量负载与 A4 不同，不据此推断速度提升。
- 静态导入检查和文件名过滤有局限。不会识别所有运行时依赖和嵌入业务代码中的秘密。摘要不验证来源。只执行可信代码，Python 无沙箱。
- 回退时停止生成和分发归档，保留开发目录。使用 B1 以前的宿主时，开发清单需移除新增的 `resources` 字段，保留素材与模块文件。
