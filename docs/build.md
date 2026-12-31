# 构建与开发

## 从源码构建

在 Windows x64 上准备 PowerShell 7.4 或更新版、Rust stable MSVC、Visual Studio 2022 的 C++ x64 工作负载、Windows SDK、Vulkan 头文件（Vulkan SDK 或 Android NDK）、Node.js 24 和 npm。在仓库根目录执行以下命令。

```powershell
rustup target add wasm32-unknown-unknown
.\build.ps1
```

默认构建还需 CMake 3.21+。生成两个 EXE 和驱动目录，检查清单与二进制文件，暂不制作安装包。首次构建需下载依赖，之后可用 `-Offline`。重新构建前请从托盘退出，在运行中的文件不会被强制覆盖。

| 命令 | 用途 |
| --- | --- |
| `.\build.ps1 -Offline -DesktopOnly -Incremental` | 快速重建桌面程序，复用已安装的前端依赖 |
| `.\packaging\check.ps1` | 只读检查桌面产物并显示 SHA-256 |
| `.\build.ps1 -CoreOnly` | 运行 Rust、原生共享内存和模拟设备测试，需要 CMake 3.21+ |
| `.\build.ps1 -Full` | 完成桌面构建、核心与界面测试、Android 调试 APK、音视频协议联测 |
| `.\android\build.ps1` | 单独构建[头显客户端](../android/README.md) |
| `.\native\build-driver.ps1 -TestGpu` | 运行真实 D3D11 和 NVENC 编码测试，不启动 SteamVR |
| `.\native\build-driver.ps1 -TestAmf` | 测试 AMD 硬编、双眼配对、实时调参和恢复，不启动 SteamVR |

`-Full` 还需要 JDK 21、Gradle 8.13、Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358 和 Android SDK CMake 3.22.1。主程序和输入组件的调试 APK 分别保留在 `android\build\outputs\apk\debug\` 和 `android\input\build\outputs\apk\debug\`。这些命令不安装应用，不启动 SteamVR，不需要头显或 Python。

## 组件

| 目录 | 职责 |
| --- | --- |
| [pc/core](../pc/core) | Rust 核心、局域网发现与会话、SteamVR 隔离启动、帧队列和 Windows 音频端点 |
| [pc/panel](../pc/panel) | Windows 入口、系统托盘与控制面板，见[音频设置](../docs/audio.png) |
| [pc/channel](../pc/channel) 与 [native](../native) | PVR1 共享内存、OpenVR 头显驱动、D3D11 合成、NVENC 与 AMF |
| [pc/protocol](../pc/protocol) 与 [protocol](../protocol) | 视频、位姿、双向音频协议以及跨语言合成样本 |
| [android](../android) | 主程序负责连接、头追、双路解码和 OpenXR 投影，独立输入组件负责旋钮和按键 |
| [modules](../modules) | 内置功能边界、Wasm 手势与导入示例 |
| [packaging](../packaging) | 桌面文件清单、产物更新与只读校验 |

## 提交规范

所有新提交均使用 Conventional Commits，标题格式为 `type(scope): description`，作用域可省略。例如 `feat(stream): support foveated video` 或 `fix(android): retry interrupted XR negotiation`。

## 验证范围

完整构建在回环地址分配临时端口，先用模拟位姿请求原生参考帧，再检查 Kotlin 接收到的 HEVC 和解压后的 RG8 平面。音频检查用三次独立连接覆盖音频输出、音频输入和双向模式，仅传输合成静音数据。测试不更改录音设备。详见[协议与复测](../protocol/README.md)。
