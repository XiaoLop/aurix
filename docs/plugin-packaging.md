# 创建、调试和打包 Python 插件

B1 面向有源码仓库的开发者。Windows 安装 [uv](https://docs.astral.sh/uv/) 后，在仓库根目录使用 PowerShell。第一次执行时 uv 为开发工具准备 Python 3.12 或以上环境和校验依赖。依赖声明位于 [CLI 入口](../scripts/aurix_plugin.py)，不随插件包发布。也可用 `uv run --script scripts/aurix_plugin.py` 替代下面的 `.urix-plugin.cmd`。

## 从零运行

```powershell
.urix-plugin.cmd create hello-world
.urix-plugin.cmd validate hello-world
.urix-plugin.cmd dev hello-world --trust --query '/hello-world hello'
.urix-plugin.cmd pack hello-world --dry-run
.urix-plugin.cmd pack hello-world
.urix-plugin.cmd validate hello-world/dist/hello-world-0.1.0.aurix
```

第三条命令返回 `HELLO`。默认生成响应式命令。`create fruit-filter --template form` 生成含布尔设置、实时筛选和重置动作的声明式表单。创建时使用当前目录下与 ID 同名的新目录，已有目录不会被覆盖。ID 使用小写字母、数字、连字符和下划线，首字符为字母或数字，最多 64 个字符，避开 Windows 设备名及[内置 ID](../plugins/bundled.json)。

| 命令 | 行为 |
| --- | --- |
| `create <id> [--template command或form]` | 生成 `plugin.json` 和 `main.py`，初始发布版本为 `0.1.0` |
| `validate [目录或归档]` | 静态检查并列出 SHA-256、字节数和包内路径。归档还检查成员、摘要和确定性布局，不在目标目录解压 |
| `dev [目录]` | 显示开发目录和声明文件。加 `--trust` 后调用真实 Worker 一次。可选 `--command <命令ID>` 和 `--query <查询>`，默认第一条命令和空查询 |
| `pack [目录] [--dry-run]` | 预览最终成员。省略 `--dry-run` 后生成并复验 `<目录>/dist/<id>-<version>.aurix`，输出整包 SHA-256 |

后三个命令省略路径时使用当前目录。成功退出码为 0。`validate` 和 `pack` 不执行插件代码。`dev --trust` 仅适用于可信源码，Python 无沙箱，可直接访问当前用户的系统资源。它使用清单默认值、空附件，直接调用命令，输出 JSON 事件，不加载宿主的密钥或保存授权，也不模拟候选匹配、面板点击或桌面交互。需要完整交互时按[开发目录说明](plugins.md#添加插件)关联源码并授权，修改后可自动重载。生成 `dist` 不触发重载。

## 选择发布文件

顶层 `resources` 是可选字符串数组，每项指向一个包内文件或递归目录。下面的片段将本地模块与素材一起纳入包中。

```json
{
  "backend": {"runtime": "python", "entry": "main.py"},
  "icon": "assets/logo.png",
  "resources": ["helper.py", "assets"]
}
```

- 根清单、Python 入口、插件和命令的文件图标自动纳入。无需重复列出。图标可位于声明的目录中。内置图标无需文件。目录必须含有效文件，不使用通配符。资源文件按实际大小写填写，路径用 `/`，代码可相对 `Path(__file__).parent` 读取。
- 只允许 `.py`、`.txt`、`.md`、`.json`、`.csv`、`.toml`、`.png`、`.jpg`、`.jpeg`、`.webp`、`.ico`、`.svg`。不自动收集未声明的相邻文件。默认排除环境文件、用户数据、开发依赖、缓存、本机配置和密钥文件。若显式纳入或它们出现在声明的目录中，直接报错。请清理发布目录或缩小选择范围。
- 禁止绝对路径、空段、点段、盘符、设备名、尾随点或空格、链接、重解析点和多重硬链接。按 Unicode NFC 和大小写折叠检查文件和目录前缀冲突。额外保留 `checksums.json`、`signature.json`、`signature.sig`，仅根目录可有 `plugin.json`。完整规则见[文件选择逻辑](../scripts/plugin_cli/payload.py)。
- 仅支持 Python 标准库、宿主 SDK 和显式纳入的自有模块。可用无面板命令和声明式界面。拒绝依赖声明、Wheel、WebView、原生工厂和 Rust 后端。工具检查 Python 语法和可识别的导入。静态分析无法证明运行时所有路径均可用，也无法识别所有动态依赖或普通文件内的明文密钥。发布前核对预览并实际调试。

## 归档契约

`.aurix` 是单个无压缩 ZIP。以下为示意布局。

```text
hello-world-0.1.0.aurix
├── checksums.json
├── plugin.json
├── main.py
├── helper.py
└── assets/
    └── logo.png
```

1. 无外层目录。源文件按原字节复制，根清单使用 UTF-8，不补写 `schemaVersion`、`priority` 等字段。`version` 遵守 SemVer，支持预发布与构建标识。发布内容变化应提升版本。同目标路径已有相同摘要时复用，摘要不同时拒绝覆盖。工具不保存跨目录的发布历史。
2. `checksums.json` 是从包内相对路径到载荷原始字节 SHA-256 小写十六进制串的对象，排除自身。按键排序、无额外空格、UTF-8、非 ASCII 字符直接编码，结尾一个 LF。摘要用于检测损坏，不能证明发布者身份。
3. 所有文件按路径 Unicode 码点升序写入。固定 ZIP 时间为 1980-01-01 00:00:00，Unix 普通文件权限 0644。无单独目录条目、注释、扩展字段或 ZIP64。使用无压缩存储避免压缩库版本影响可复现性。校验时重建并比对归档，手工重新压缩可能导致失败。
4. 包体上限 100 MiB，展开上限 500 MiB，最多 5000 个文件，均含摘要文件。无压缩格式实际先受包体限制。根清单上限 1 MiB。包内路径最多 240 个 UTF-16 代码单元，输出文件名最多 255 个。临时包通过复验后再发布。

应用内导入、更新和卸载属于 B2。当前直接关联开发目录即可运行，不要将未确认来源的包解压到应用内置目录。
