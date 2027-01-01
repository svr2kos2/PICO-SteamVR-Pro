# 构建与开发

## 环境准备

在 **Windows x64** 上构建桌面端需要：

- PowerShell 7.4+
- Rust stable MSVC，并添加 wasm 目标：`rustup target add wasm32-unknown-unknown`
- Visual Studio 2022（C++ x64 桌面开发工作负载）与 Windows SDK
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

- 主程序：`android\build\outputs\apk\debug\psvrp-headset-debug.apk`
- 可选输入组件：`android\input\build\outputs\apk\debug\input-debug.apk`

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
