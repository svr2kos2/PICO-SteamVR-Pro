# 构建与开发

## 从源码构建

在 Windows x64 上准备 PowerShell 7.4 或更新版、Rust stable MSVC、Visual Studio 2022 的 C++ x64 工作负载、Windows SDK、Vulkan 头文件（Vulkan SDK 或 Android NDK）、CMake 3.21+、Node.js 24 和 npm。在仓库根目录执行以下命令。

```powershell
rustup target add wasm32-unknown-unknown
.\build.ps1
```

默认只构建桌面端并校验文件清单和二进制文件。直接运行 `dist\PSVRP.exe`，部署时将 `psvrp-core.exe`、`psvrp_pro\` 和 `psvrp_lighthouse\` 一起放在主程序旁。详见[运行与更新](../packaging/README.md#运行)。

首次构建需联网下载依赖，缓存齐全后可加 `-Offline`。重建前退出已加载 OpenXR 层的游戏，并在托盘选择「退出 PSVRP」。脚本不会强制覆盖使用中的文件。

| 命令 | 用途 |
| --- | --- |
| `.\build.ps1 -Offline -DesktopOnly -Incremental` | 快速重建桌面程序，复用已安装的前端依赖 |
| `.\packaging\check.ps1` | 只读检查桌面产物并显示 SHA-256 |
| `.\build.ps1 -CoreOnly` | 运行 Rust、Wasm 手势、原生共享内存和模拟设备测试 |
| `.\build.ps1 -Full` | 构建桌面端和两个 Android 调试 APK，运行核心、面板、Android 测试及音视频协议联测 |
| `.\android\build.ps1` | 单独构建[头显主程序和输入组件](../android/README.md#从源码构建) |
| `.\native\build-driver.ps1 -TestGpu` | 运行真实 D3D11 和 NVENC 编码测试，不启动 SteamVR |
| `.\native\build-driver.ps1 -TestAmf` | 测试 AMD 硬编、双眼配对、实时调参和恢复，不启动 SteamVR |

构建 Android 端（包括 `-Full`）还需要 JDK 21、Gradle 8.13、Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358 和 Android SDK CMake 3.22.1。首次构建会下载 PICO Spatial SDK 和 OpenXR 依赖。上述命令不安装应用，不启动 SteamVR，不需要头显或 Python。

[安装到头显](../android/README.md#安装到头显)时使用以下产物。

- 主程序 `android\build\outputs\apk\debug\psvrp-headset-debug.apk`
- 可选输入组件 `android\input\build\outputs\apk\debug\input-debug.apk`

## 多语言与界面检查

以下检查独立于 `-Full`。在仓库根目录执行，资源检查需要 Python 3，面板测试需要已安装的前端依赖和 Edge。首次运行可先完成默认桌面构建。

```powershell
python tools/check_locales.py
npm.cmd --prefix pc/panel run test:locales
npm.cmd --prefix pc/panel run test:ui
```

资源检查会比对头显端四种语言的文本键和格式参数。两项[面板测试](../pc/panel/README.md#联调与测试)在无界面浏览器中使用模拟状态，不连接头显。

## 组件

| 目录 | 职责 |
| --- | --- |
| [pc/core](../pc/core) | Rust 核心、局域网发现与会话、SteamVR 隔离启动、帧队列和 Windows 音频端点 |
| [pc/panel](../pc/panel) | Windows 入口、系统托盘与[控制面板](../pc/panel/README.md)（Tauri 2、Svelte、TypeScript） |
| [pc/channel](../pc/channel) 与 [native](../native) | PVR1 共享内存、OpenVR 头显驱动、Lighthouse 代理、D3D11 合成、NVENC、AMF 和 OpenXR 四视图层 |
| [pc/protocol](../pc/protocol) 与 [protocol](../protocol) | 视频、位姿、双向音频协议以及跨语言合成样本 |
| [android](../android) | Kotlin 与 PICO Spatial UI 连接页、追踪、双路解码和 OpenXR 投影，独立输入组件负责旋钮和按键 |
| [modules](../modules) | 内置功能边界、Wasm 手势与导入示例 |
| [packaging](../packaging) | 桌面文件清单、产物更新与只读校验 |

## 提交规范

所有新提交均使用 Conventional Commits，标题格式为 `type(scope): description`，作用域可省略。例如 `feat(stream): support foveated video` 或 `fix(android): retry interrupted XR negotiation`。

## 验证范围

完整构建在回环地址分配临时端口，先用模拟位姿请求原生参考帧，再检查 Kotlin 接收到的 HEVC 和解压后的 RG8 平面。音频检查用三次独立连接覆盖音频输出、音频输入和双向模式，仅传输合成静音数据。测试不更改录音设备。详见[协议与复测](../protocol/README.md)。
