# 构建与开发

## 环境准备

在 **Windows x64** 上构建桌面端需要：

- PowerShell 7.4+
- Rust stable MSVC，并添加 wasm 目标：`rustup target add wasm32-unknown-unknown`
- Visual Studio 2022 或 2026（C++ x64 桌面开发工作负载）与 Windows SDK
- Vulkan 头文件（Vulkan SDK 或 Android NDK）
- CMake 3.21+
- Node.js 24 与 npm

构建 Android 端（含 `-Full`）额外需要：

- JDK 21、Gradle 8.13
- Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358、SDK CMake 3.22.1

以上命令均不安装 APK、不启动 SteamVR，也不需要头显或 Python。

## 常用构建命令

在仓库根目录运行：

```powershell
rustup target add wasm32-unknown-unknown
.\build.ps1
```

首次构建需联网下载依赖；缓存齐全后可加 `-Offline`。重建前先退出已加载 OpenXR 层的游戏，并在托盘选择「退出 PSVRP」。产物输出到 `dist\`，部署时必须保持目录完整，见[运行说明](../packaging/README.md#运行)。

| 命令 | 用途 |
| --- | --- |
| `.\build.ps1 -Offline -DesktopOnly -Incremental` | 快速重建桌面端，复用已安装的前端依赖 |
| `.\packaging\check.ps1` | 只读检查 `dist\` 清单并打印 SHA-256 |
| `.\build.ps1 -CoreOnly` | 运行 Rust、Wasm 手势、共享内存和模拟设备测试 |
| `.\build.ps1 -Full` | 构建桌面端与两个调试 APK，运行核心、面板、Android 和音视频协议联测 |
| `.\android\build.ps1` | 单独构建[头显主程序和输入组件](../android/README.md#从源码构建) |
| `.\native\build-driver.ps1 -TestGpu` | 运行真实 D3D11 + NVENC 编码测试（不启动 SteamVR） |
| `.\native\build-driver.ps1 -TestAmf` | 运行 AMD AMF 编码、双眼配对、实时调参测试（不启动 SteamVR） |

调试 APK 输出位置（[安装步骤](../android/README.md#安装到头显)）：

- 主程序（内置已签名输入组件）：`android\build\outputs\apk\debug\psvrp-headset-debug.apk`
- 独立调试用输入组件：`android\input\build\outputs\apk\debug\input-debug.apk`

## GitHub Actions

[构建工作流](../.github/workflows/build.yml)在分支推送、PR 和手动触发时执行。Ubuntu 检查格式、资源和纹理诊断工具。Windows 运行完整构建、两种 Android 构建变体、协议联调、着色器测试、Edge 无头界面测试和分发校验。GPU 编码、SteamVR 和头显交互仍需实机验收。

- 推送到 `main` 或手动运行分支时生成保留 3 天的预览包，内含 Windows ZIP、一个头显 APK 和 SHA-256 清单。预览包使用构建机的调试签名，不同构建机生成的 APK 可能无法互相覆盖。不要用它覆盖已有个人数据的设备。
- 推送 `vX.Y.Z` 标签前，统一 Rust 工作区、面板 Cargo、npm、Tauri 和两份 Android 版本，两个 Android 应用一起递增 `versionCode`。开发版后缀会阻止正式发布。
- 标签任务先检查未签名产物。仅供签名任务使用的 `unsigned-staging` 保留 1 天，不可直接安装。正式任务使用同一把密钥先签输入组件，嵌入主包的 `assets/input.apk`，重新对齐并签主包。两个签名证书指纹和组件字节都通过校验后才创建 Release 草稿。Windows ZIP 暂无自研二进制的 Authenticode 签名。确认实机验收通过后手动发布。

### APK 签名演练

在 Actions → [Verify APK signing](../.github/workflows/verify-signing.yml) 选择 `main` 手动运行。构建任务只上传保留一天的未签名 APK。独立的签名任务经环境审核后使用正式密钥，在临时目录完成与正式发布相同的签名、证书指纹、版本、包名、对齐和内嵌组件校验。支持开发版版本名，不上传签名包，不创建标签、草稿或 Release。日常 CI 用一次性证书测试成功和证书不匹配两条路径。

在仓库 Settings → Environments 配置 `release`，仅允许 `main` 分支及受保护的 `v*` 标签，并设置审核人。批准前核对提交及工作流代码。只在该环境提供以下值，切勿将密钥放入仓库、缓存或 Actions 产物。

| 环境配置 | 内容 |
|---|---|
| Secret `APK_KEYSTORE_BASE64` | 正式签名库的单行 Base64 |
| Secret `APK_KEY_ALIAS` | 密钥别名 |
| Secrets `APK_STORE_PASSWORD`、`APK_KEY_PASSWORD` | 签名库和密钥密码 |
| Variable `APK_CERT_SHA256` | 正式签名证书的 SHA-256 指纹 |

本地演练时，在干净工作区将 `STEAMVR_PATH` 设为空目录，运行 `.\android\build.ps1 -Release` 和 `python packaging/ci.py stage-apks`。在独立进程中提供以上环境变量并运行 `python packaging/ci.py verify-signing`。签名库和密码应分别安全备份，后续更新两份 APK 必须沿用相同证书。调试包无法直接覆盖正式签名版本。

本地复查可在全新工作目录中将 `STEAMVR_PATH` 指向空目录，依次运行 `.\build.ps1 -Full`、`.\android\build.ps1 -Release`、`python -B packaging/test_ci.py` 和 `python packaging/ci.py prepare`。需要 Python 3.11+、`JAVA_HOME` 和 `ANDROID_HOME`。脚本拒绝覆盖已有的 `target/packages/preview`，也会拒绝包含本机 SteamVR 模型的分发包。四个协议样本供头显离线诊断使用。

## 多语言与界面检查

这组检查不在 `-Full` 内。资源检查需要 Python 3，面板测试需要前端依赖和 Edge（可先跑一次默认桌面构建）：

```powershell
python tools/check_locales.py
npm.cmd --prefix pc/panel run test:locales
npm.cmd --prefix pc/panel run test:ui
```

`check_locales.py` 校验头显端四语键名与格式参数；后两项用无头浏览器跑面板 UI 与四语回归。

构建桌面端后，可单独验证 SteamVR 面板的指针事件、隐藏 WebView2、纹理像素和下拉选择。测试使用临时 WebView2 配置，模拟 OpenVR 事件，不启动 SteamVR。

```powershell
cargo test --offline --locked --manifest-path pc/panel/src-tauri/Cargo.toml --features tauri/custom-protocol hidden_dashboard -- --ignored
```

## 目录结构

| 目录 | 职责 |
| --- | --- |
| [pc/core](../pc/core) | Rust 核心、局域网发现与会话、SteamVR 启动隔离、帧队列、Windows 音频 |
| [pc/panel](../pc/panel) | Windows 主入口、托盘与控制面板（Tauri 2 + Svelte + TypeScript） |
| [pc/channel](../pc/channel)、[native](../native) | `PVR1` 共享内存、OpenVR 头显驱动、Lighthouse 代理、D3D11 合成、NVENC/AMF、OpenXR 四视图层 |
| [pc/protocol](../pc/protocol)、[protocol](../protocol) | 视频、位姿、双向音频协议与跨语言合成样本 |
| [android](../android) | Kotlin + PICO Spatial UI 连接页、追踪、双路解码与 OpenXR 投影；`input/` 为独立按键服务 |
| [modules](../modules) | 功能边界、Wasm 手势预装模块与 Rust SDK 示例 |
| [packaging](../packaging) | `dist\` 文件白名单、打包更新与只读校验 |

## 提交规范

使用 Conventional Commits：`type(scope): description`（scope 可选），例如：

- `feat(stream): support foveated video`
- `fix(android): retry interrupted XR negotiation`
