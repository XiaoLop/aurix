# B2 本地插件安装与版本管理验收

2026-12-17 · Windows x64 · [路线图](plugin-system-v3-roadmap.md) · [安装指南](../docs/plugin-packaging.md#安装与版本管理)

代码和自动化验收完成。发布前仍需全新 Windows 用户环境的桌面验收。未运行安装向导或修改当前用户的文件关联。

## 实现和验证范围

| 场景 | 结果 |
| --- | --- |
| 三种入口 | 文件选择、主窗口与设置拖放、双击启动参数统一送到后台预检和用户确认页。单实例用数据目录下 plugin-inbox 传递路径。混合拖放测试保留普通附件。 |
| 静态校验 | Rust 校验 B1 的无压缩 ZIP、目录一致性、文件名和路径冲突、大小、CRC、逐文件 SHA-256、入口、资源、宿主兼容和保留 ID。包体 100 MiB、5000 文件、清单 1 MiB。取消预览及故障注入均未触发模块顶层标记。Python 语法和导入分析由打包 CLI 负责。 |
| 事务 | 确认时使用内存中已校验的包。按 ID 获取系统文件锁并复核快照。写入待清理记录，同卷暂存，移动后校验，再原子替换指针。确认后暂时撤下旧会话，成功或失败均请求重新扫描。 |
| 故障恢复 | 覆盖重复并发确认、锁冲突、重复条目、截断、虚报大小、篡改、重复安装和降级。模拟写入空间不足、切换前失败和注册失败。通过测试中断并重新创建 Store 验证切换前保留旧版、切换后保留有效新版。未填满物理磁盘或强制断电。 |
| 更新和回退 | 真实 Worker 依次返回 saved-1.0.0、saved-2.0.0、saved-1.0.0。回退复核目标摘要。损坏活动版本可恢复上一版，两版均不可用时保留异常项供卸载。首次执行错误不会自动重放。 |
| 卸载 | 保留配置后重装可读原值，清除后数据目录消失。Windows 文件句柄占用时先停用，释放后扫描完成清理。凭据由 A3 测试覆盖，未端到端验证带凭据的卸载。 |

## 可重复的检查

使用隔离源码副本、临时数据目录和测试凭据。扩展测试使用已准备的 uv 缓存和 Python 环境。真实用户配置未参与测试。

| 检查 | 结果 |
| --- | --- |
| cargo test --workspace --release --locked | 160 通过，29 默认跳过 |
| cargo test --release --locked -- --ignored plugins:: ui::palette:: a4_capture --skip a0_ --test-threads=1 | 22 通过，含两个安装事务测试 |
| python -B -m unittest discover -s python/tests | 9 通过 |
| uv run scripts/test_plugin_cli.py | 10 通过 |
| uv run --no-project --with jsonschema python scripts/check_plugin_schema.py | 9 个有效、21 个无效样本符合预期 |
| cargo build --release --locked、packaged 发布构建、Inno Setup 6 | 通过，在临时目录生成 AURIX-0.1.0-x64-Setup.exe |

### 安装版运行时

1. 用 CLI 创建 hello-world，先打包 0.1.0，修改版本为 0.2.0 并声明 network 后再打包。两包放在同一目录。准备正式发布脚本暂存的 payload，包含内置插件、SDK 和嵌入式 Python 3.14.10。
2. 用 cargo test --release --locked --features packaged --bin aurix --no-run 生成测试程序，复制到 payload 根目录。设置 AURIX_B2_PACKAGE 为首包绝对路径、AURIX_DATA_DIR 为不存在的中文带空格目录。移除 AURIX_PYTHON、XL_TOOLS_PYTHON、PYTHONPATH，PATH 仅保留 Windows System32。
3. 在独立进程执行测试程序并传入 --ignored b2_packaged_import。安装、禁用、核对新增权限、更新、重新加载注册表、确认仍禁用、启用、执行 /hello-world hello 得到 HELLO、清除卸载均通过。此测试使用发布布局和真实解释器，未经过安装向导。

### 性能

另跑默认跳过的 a0_registry_and_preview_timings 和 scripts/benchmark_palette.ps1 -Samples 20。两轮均完成，四个内置插件，数据目录为空。

| 指标 | 第一轮 P95 | 第二轮 P95 | B1 P95 |
| --- | ---: | ---: | ---: |
| 可搜索 ms | 82.21 | 80.79 | 89.62 |
| 首帧 ms | 65.00 | 61.30 | 69.36 |
| 冷预览 ms | 280.11 | 269.70 | 271.03 |
| 热预览 ms | 123.60 | 123.01 | 123.16 |
| 空闲 MiB | 30.85 | 30.89 | 30.81 |
| 扫描匹配 ms | 7.23 | 6.54 | 6.31 |

扫描首轮比 B1 高 14.6%，复测高 3.6%。与 A0 的可搜索 56.08 ms、扫描 1.71 ms 仍有差距。B1 已有该差距，期间增加了配置、发现和内容校验，本轮未单独测量各项开销。没有测大量已安装插件或接近包上限时的峰值内存。

## 待手测及回退

- 在无系统 Python 的新 Windows 用户下安装，分别验证首次双击、已运行时双击、文件选择和拖放。先取消，再确认并运行示例。检查非默认关联、卸载关联清理、更新中退出、开发目录解除关联后源码保留。
- 尚未完成 make dev 桌面全流程。29 项默认跳过中还有 5 项依赖快捷方式启动、滚动截图、缩略图窗口、OCR 模型样图及截图翻译环境。
- 发布包未签名，Python 无沙箱。仅接收可信来源。第三方依赖隔离属于 B3，WebView 属于 C 阶段。
- 单插件异常优先回退。宿主回退到 B1 时停止导入，保留 plugin-state、plugins、plugin-data、数据库和凭据。B1 不加载这些用户版本。回退代码不会恢复业务数据快照。
