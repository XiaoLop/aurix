# AURIX Windows 发布

## 试打包

在 GitHub Actions 的 Release 页面选择 Run workflow。手动运行始终使用一次性 Ed25519 密钥，不需要正式密钥，也不会创建 Release。通过 CI 后，在 Windows x64 MSVC 上构建并上传 `aurix-windows-x64`，保留 7 天。试打包公钥见日志，下载地址指向拟发布的标签，实际发布前可能不可用。

## 首次配置

1. 在可信机器的仓库根目录执行以下 PowerShell 命令。私钥文件必须位于仓库外，脚本拒绝覆盖已有文件。使用仅本人可访问的目录并妥善备份。

   ```powershell
   uv run --locked scripts/release.py keygen --key-file "$HOME/aurix-release.key"
   ```

2. 在 GitHub 仓库 Settings → Environments 创建 `release`。将文件中的单行 Base64 私钥保存为环境 Secret `AURIX_SIGNING_KEY`。将终端输出的等号右侧完整值（保留末尾填充符）保存为仓库级 Actions Variable `AURIX_PUBLIC_KEY`。两者解码后分别是 32 字节的 Ed25519 种子和原始公钥。打包时客户端会内置该公钥与当前仓库名。不要把私钥上传到仓库、日志或构建产物中。
3. 限制该环境仅允许 `v*` 标签，建议启用发布审核和标签保护，限制标签的创建、更新和删除。发布前审核标签指向的代码及工作流。确认仓库允许发布任务使用具有 contents 写权限的 GITHUB_TOKEN。
4. 先完成手动试打包，在干净的 Windows 环境验证安装、OCR、插件与覆盖升级，并核对第三方分发许可。

## Windows Authenticode

要让普通用户的 Windows 验证发布者身份，需要公有信任代码签名证书。先核实 [Microsoft Artifact Signing 的地区、身份审核和订阅要求](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart)。目前个人申请仅限美国和加拿大。中国大陆主体不在当前公有信任支持地区内。若不符合条件，保留现有更新签名并选用当地可申请的公有信任代码签名服务，接入相应供应商后再启用。自签名和 Private Trust 证书无法让普通用户的 Windows 自动信任发布者。

1. 在 Azure 完成 Public Trust 身份验证并创建 Public Trust 证书配置。确认发布者名称、地区和费用。创建专用 Entra 应用，仅在该证书配置范围授予 `Artifact Signing Certificate Profile Signer` 角色。
2. 为应用添加 GitHub OIDC 联合身份凭据。颁发者填 `https://token.actions.githubusercontent.com`，受众填 `api://AzureADTokenExchange`。本仓库使用不可变身份，主题填 `repo:XiaoLop@136167280/aurix@1508049208:environment:authenticode`。仓库转移或更改 OIDC 设置后，重新查询 GitHub Actions OIDC customization 的 `sub_claim_prefix`。不要配置分支通配或给 `windows-build` 授权。
3. 在 GitHub Settings → Environments 下确认 `authenticode` 仅允许 `v*` 标签，建议启用必需审核人。包构建使用独立环境，Ed25519 私钥仍仅在 `release` 环境使用。不要上传 PFX、Azure 客户端密钥或访问令牌。
4. 在仓库 Settings → Secrets and variables → Actions → Variables 中创建下表的仓库变量。配置值可被工作流读取，发布者主体会写入日志。

| 变量 | 取值 |
| --- | --- |
| `AZURE_CLIENT_ID` | 专用应用的客户端 ID |
| `AZURE_TENANT_ID` | Entra 租户 ID |
| `AZURE_SUBSCRIPTION_ID` | Azure 订阅 ID |
| `AURIX_SIGN_ENDPOINT` | 账户区域地址，例如 `https://eus.codesigning.azure.net/` |
| `AURIX_SIGN_ACCOUNT` | Artifact Signing 账户名称 |
| `AURIX_SIGN_PROFILE` | 公有信任证书配置名称 |
| `AURIX_SIGN_PUBLISHER` | 从配置下载公钥证书后，用 PowerShell `(Get-PfxCertificate ./publisher.cer).Subject` 读取的完整 Subject，保留大小写和空格 |

最后将仓库变量 `AURIX_AUTHENTICODE` 设置为 `enabled`。未设置时，标签发布会警告并沿用仅签更新的流程。启用后任何签名、发布者、时间戳或信任验证失败均中止发布。手动试打包始终跳过 Azure 签名。首次启用建议先发布一个新预发布版本，确认签名再发布稳定版。

流水线先签主程序，再打包并签安装包，均使用 SHA-256 和 RFC 3161 时间戳。随后才计算最终安装包的哈希并生成 Ed25519 更新签名。不要替换已发布版本的文件。下载新版本后，可用 `./scripts/verify_authenticode.ps1 -Path <文件路径> -Publisher <完整主体>` 分别验证安装包和安装后的 aurix.exe。在干净 Windows 环境通过浏览器下载，保留来源标记并观察首次启动提示。[SmartScreen](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation) 还会评估文件及发布者信誉，新签名文件仍可能出现警告。

## 发布

更新 Cargo.toml 的包版本，同步 Cargo.lock 并提交。对已审核且已推送的提交创建对应标签，例如版本为 0.2.0 时执行以下命令。

```powershell
git tag v0.2.0
git push origin v0.2.0
```

标签必须精确匹配 `v<版本>`。支持 `v0.2.0-rc.1` 等预发布版本，不接受加号构建元数据。推送标签会运行版本校验、CI、打包、签名和验签，然后创建带自动发行说明的草稿，上传完成后公开。已有同名发布不会被覆盖。上传中断后先检查并处理残留草稿，再重跑发布任务。

## 升级回归与故障恢复

Release 在生成正式安装包前运行隔离升级测试。任一断言失败会中止打包。本地准备好 README 中的 Windows 打包依赖后运行：

```powershell
uv run --no-project --isolated --with packaging==25.0 --with pywin32==311 --python 3.12 python scripts/package_windows.py --verify-upgrade
```

测试使用临时目录中的模拟旧版、当前构建的完整文件和单独编译的 Inno Setup 测试安装器。测试安装器禁用文件关联、快捷方式、卸载注册和关闭其他程序，重启步骤改为由内置 Python 写入标记。测试使用随机命名的 Windows 测试凭据，结束时删除该凭据，不读取用户已有的 API Key。

测试先锁定旧程序并确认安装失败，再释放文件并重试。测试检查设置数据库、插件目录和用户数据、凭据、重启标记、安装文件哈希、Python 导入及 OCR 语言列表。

稳定版公开后，在 GitHub Actions 手动运行「Verify online upgrade」，选择与最新稳定版版本号一致且含该工作流的分支。工作流在一次性 Windows 环境安装正式 v0.1.0，开启自动下载，等待旧客户端从 GitHub 获取最新版并校验文件。随后结束测试进程，由 v0.1.0 源码编译的测试模拟安装确认，调用原更新模块启动安装器。验收检查注册表版本、程序文件变化、新进程、安装标记清理和测试数据保留。此流程使用 Mesa 软件渲染，不覆盖界面点击、正常退出或完整用户数据库迁移。

下载中断时可重新下载。安装失败后重开旧版本，在「关于与更新」重试。客户端启动时及安装前都会重新验证缓存，校验不通过时请重新下载。旧版无法打开时，从可信的 GitHub Release 获取安装包覆盖安装，保留用户数据目录。此流程不提供自动回滚。

## 更新文件

在「设置 → 关于与更新」查看当前版本和上次检查时间。首次启动等待 30 秒，后续按上次成功检查时间间隔 24 小时检查稳定版。从 v0.1.1 起，检查失败后，运行中的客户端会在 15 分钟后自动重试。发现新版本时，Dock 设置图标和设置侧栏会显示提示圆点。点击「查看更新内容」可打开对应的 GitHub Release。

默认只检查，自动下载需手动开启。取消下载在下一次网络读取结束时生效。下载完成后点击「重启并更新」，保存工作后再选择「确认重启并安装」。选择稍后提醒或稍后安装会暂时隐藏提示圆点。跳过某个版本后，手动检查仍可重新找到它。

「接收预发布版本」默认关闭。开启后检查 GitHub Releases API 最近 30 条发布记录，在同时包含清单及签名文件的非草稿版本中按 SemVer 选择最高版本。客户端仍会校验清单签名、安装包签名及版本号。关闭后恢复稳定版来源，不会降级已安装的程序。

开发构建和未配置更新源的本地安装包不会联网检查。需要在本地构建可更新的安装包时，在运行 `make package` 前设置 `AURIX_UPDATE_REPO`（格式为 `OWNER/REPO`）和 `AURIX_PUBLIC_KEY`。更换签名密钥会导致已安装客户端拒绝新的签名，发布前须安排密钥迁移。

更新清单保存在设置数据库中，安装包缓存于数据目录的 `updates/AURIX-Setup.exe`。安装前重新验证文件，再等待主程序正常退出。只有更新流程使用的静默安装参数会触发安装后自动启动。

稳定版清单位于 `https://github.com/OWNER/REPO/releases/latest/download/latest.json`。预发布版本使用对应标签的下载地址。

- `latest.json.sig` 是对清单原始字节的 Ed25519 签名，采用标准 Base64。客户端先验签，再解析 JSON，并拒绝旧版本。
- `platforms.windows-x86_64` 包含安装包 URL、字节数、SHA-256 和安装包原始字节的 Ed25519 签名。签名也保存为同名 `.exe.sig`。下载后必须验签才能执行。
- `SHA256SUMS.txt` 提供安装包散列，供手动核对。更新签名与 Windows Authenticode 代码签名相互独立，本流程未配置后者。
- 手动构建与正式发布均使用固定哈希的 OCR 引擎和中英文模型。若运行器没有 GNU strip，安装包会保留 OCR 调试信息，体积会增加。
