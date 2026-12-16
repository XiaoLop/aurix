# A3 插件配置、密钥与授权验收

2026-12-16 · Windows x64 · Rust GNU Release · [路线图](plugin-system-v3-roadmap.md) · [配置说明](../docs/plugins.md#配置与权限)

## 验收结论

A3 四项改造已接通，自动化验收通过。Windows 凭据管理器在本机可读写。测试使用隔离源码副本、新数据目录和合成凭据，排除项目 `.env` 与 Python 缓存。当前保留未迁移翻译插件的旧配置读取路径，迁移、首次保存或恢复默认后停用回退。没有设定全局移除日期。

| 场景 | 检查结果 |
| --- | --- |
| 表单 | 七种控件在 egui 无窗口环境绘制，未自动授权或提交。字段规则检查类型、范围、选项和默认值 |
| 失败回滚 | 使用真实 Windows 凭据接口写入合成值，模拟设置文件替换失败，重新加载仍读到旧值。设置文件未含测试明文。空输入保留，显式清除后旧引用不可读 |
| 来源和授权 | 同 ID 更换来源不能通过恢复默认覆盖原配置。开发插件未授权时无自动预览，授权运行后撤回网络权限会阻止再次调用 |
| 翻译 | 验证旧火山和 Azure 键、区域、优先级和显式空值。重复迁移保持新值，翻译配置损坏时计算器可用 |
| 两个真实 Worker | 各进程的只读 SDK 仅含自己的测试值。仅左侧收到勾选的环境映射。保存左侧配置后左侧 PID 改变，右侧 PID 保持 |
| 诊断 | 让两侧输出测试密钥并返回业务错误，检查错误和插件日志遮盖原文。撤权后诊断显示与复制仍按当前凭据遮盖 |

## 复验命令

使用 [GNU 环境脚本](../scripts/rust-gnu-env.ps1)，设置 `AURIX_PYTHON` 指向 Python，`AURIX_A3_UNRELATED` 为合成标记。扫描计时单独使用尚不存在的 `AURIX_DATA_DIR`。

| 命令 | 结果 |
| --- | --- |
| `cargo build --release --locked` | 工作树构建通过 |
| `cargo test --workspace --release --locked` | 主程序 148、SDK 2、翻译 5 项通过，默认跳过 24 项 |
| `cargo test --release --locked -- --ignored plugins:: ui::palette:: --skip a0_ --test-threads=1` | 17 项通过 |
| `python -B -m unittest discover -s python/tests` | 仓库虚拟环境 6 项通过 |
| `uv run --no-project --with jsonschema python scripts/check_plugin_schema.py` | 8 份有效和 15 份无效样本符合预期 |
| `cargo test --release a0_registry_and_preview_timings -- --ignored --nocapture` | 通过 |
| `pwsh -NoProfile -File scripts/benchmark_palette.ps1 -Samples 20` | 20 轮通过，每轮确认 Worker 在 5 秒内退出 |

## 性能与限制

首次运行面板基准时，测试插件依赖已移除的 `AURIX_DATA_DIR`。改为从测试文件位置定位临时目录后复测。以下使用 [A2 历史数据](plugin-system-a2-acceptance.md) 比较。预览包含 120 ms 防抖。

| 指标 | A2 P95 | A3 P50 | A3 P95 |
| --- | ---: | ---: | ---: |
| 启动到可搜索，ms | 130.40 | 75.29 | 80.04 |
| 进入测试到首帧，ms | 111.11 | 57.17 | 61.85 |
| 首次预览，ms | 269.37 | 264.26 | 274.61 |
| 热预览，ms | 123.47 | 122.48 | 123.31 |
| 空闲工作集，MiB | 30.59 | 30.68 | 30.77 |
| 扫描到匹配，ms | 6.44 | 5.06 | 6.97 |

首次预览 P95 增加 5.24 ms，扫描增加 0.53 ms。基准使用计算器，未量化带密钥请求同步读取凭据的耗时。跨批次数据受机器负载影响。

- Python 仍按用户身份直接访问系统。环境隔离和宿主授权无法限制其自行读文件或联网。只关联可信目录。日志遮盖针对已知原文，无法保证识别经过转换的内容或已删除的历史凭据。
- 仍有 5 项依赖真实桌面、OCR 或外部程序的测试未运行。未手动操作真实桌面表单、调用线上翻译或制作并安装干净安装包。打包排除规则已改，安装产物仍需发布前检查。
- 回退时保留旧文件、配置和凭据引用。旧插件按字段单独确认环境映射，避免恢复全局注入。旧文件中的明文需由用户确认后清理。
