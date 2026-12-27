# PICO SteamVR Pro

为 PICO 头显开发的 Windows 串流主机与 Android 客户端。目标是在原版 SteamVR 上提供视频、头手追踪和双向音频。PC 使用 Rust 与 C++，桌面面板使用 Tauri 2、Svelte 和 TypeScript，头显客户端使用 Kotlin。

**当前为串流开发预览。** 原版 SteamVR 通过独立 OpenVR 驱动、D3D11 和 NVIDIA NVENC 将双眼画面编码为单路 HEVC Atlas。头显使用 MediaCodec 解码、Vulkan 渲染，通过 OpenXR 回传头部位姿和经授权的眼动数据。启用注视点编码后，头显将同一帧直接提交为全视场和高清区两个双眼 Projection 图层。已支持双向音频。手部与控制器输入和 AMD 编码仍待接入。

![桌面控制面板](docs/overview.png)

桌面程序内置 [OpenXR 四视图](tools/quad-views/README.md)，默认关闭。在「画面」开启「注视点编码」和「OpenXR 四视图」，在头显授权眼动后，高清区可跟随视线。使用 SteamVR 作为 OpenXR 运行时，等头显开始串流后从原入口启动游戏的 OpenXR 模式。兼容的 D3D11、D3D12 和 Vulkan 游戏可以直接渲染全视场和高清区，仍编码为一张 Atlas。画面页的当前会话显示实际采用的模式。

## 启动桌面程序

保留 `dist` 内的 `PSVRP.exe`、`psvrp-core.exe` 和 `psvrp_pro\` 驱动目录。面板需要 Windows x64 和 WebView2。关闭面板窗口后托盘继续工作。再次打开主程序会显示已有实例的窗口。

1. 电脑需要已初始化的 SteamVR 和支持 NVENC API 13、HEVC 的 NVIDIA 显卡及驱动。先关闭已有 SteamVR。头显安装[调试 APK](android/README.md)。
2. 电脑和头显接入同一可信局域网。打开 `PSVRP.exe` 即自动开始监听。「概览」可随时关闭或开启服务。若 Windows 提示联网，仅在可信专用网络允许核心通信。
3. 在头显打开 PICO SteamVR Pro，点击「发现电脑」或输入电脑 IPv4，使用端口 `9944`。点击「开始串流」。拿到有效双眼视锥和头部位姿后，电脑自动启动独立 SteamVR 会话。
4. 面板显示「正在串流」后可启动 VR 场景。短时断线后可从同一头显 IP 在 30 秒内重新连接。点击「停止串流」结束该 SteamVR 会话，保留主程序与核心。

**仅在可信局域网开启服务。** 局域网设备可直接发起串流、启动 SteamVR 并接收画面。服务不验证对方身份。发现使用 UDP，视频、头部位姿和已授权的眼动数据经 TCP 明文传输。请勿开放到公网。无需注册系统驱动、改写 SteamVR 文件、安装 OpenHouse 或使用 ADB 转发。详见[联调与实测](docs/streaming.md)。

在[音频设置](docs/audio.png)选择设备和麦克风处理模式。**音频输出**默认使用 Windows 的默认播放设备，也可指定设备。连接的头显能听到该设备上所有应用的声音。**音频输入**默认关闭。选择虚拟麦克风后，需在头显连接页允许本次录音，并在 VRChat 等应用里选择同一虚拟麦克风。保存后，关闭的方向立即停止，其他改动在头显下次连接时生效。见[音频说明](docs/streaming.md#音频)。

在[画面设置](docs/video.png)调整单眼渲染比例，查看双眼视频尺寸与平均预估 PPD。[PICO Space Pro](https://www.picoxr.com/cn/products/pico-space-pro/specs) 单眼 3840 × 3552 对应 100%。范围为 25%–200%。串流时自动向 SteamVR 提供眼动输入，均匀编码也能使用。开启注视点编码时，高清区跟随有效视线，未授权或视线无效时固定在中心。编码预设和目标码率可单独调节。保存后需停止串流、重新开启服务并从头显连接，应用自动重启本次 SteamVR。短时重连沿用当前设置。

每次串流都会请求眼动，拒绝授权仍可串流。若需与本机应用联动，请在[设置页](docs/settings.png)开启「共享输入数据」。此项默认关闭，切换立即生效。开启后，同一 Windows 会话的应用可通过[共享内存](docs/inputs.md)读取头姿、瞳距和已授权的合并视线。关闭共享仍可使用 SteamVR 眼动、四视图和注视点编码。如需禁用采集，请在头显的系统设置中撤销本应用的眼动权限。

```powershell
.\dist\PSVRP.exe          # 打开面板
.\dist\PSVRP.exe --tray   # 仅启动托盘
.\dist\PSVRP.exe --quit   # 退出正在运行的实例
```

从托盘退出或主程序意外结束时，系统会回收该实例启动的核心。具体行为见[桌面预览说明](packaging/README.md)。

## 从源码构建

在 Windows x64 上准备 PowerShell 7.4 或更新版、Rust stable MSVC、Visual Studio 2022 的 C++ x64 工作负载、Windows SDK、Vulkan 头文件（Vulkan SDK 或 Android NDK）、Node.js 24 和 npm。在仓库根目录执行以下命令。

```powershell
.\build.ps1
```

默认构建还需 CMake 3.21+。生成两个 EXE 和驱动目录，检查清单与二进制文件，暂不制作安装包。首次构建需下载依赖，之后可用 `-Offline`。重新构建前请从托盘退出，在运行中的文件不会被强制覆盖。

| 命令 | 用途 |
| --- | --- |
| `.\build.ps1 -Offline -DesktopOnly -Incremental` | 快速重建桌面程序，复用已安装的前端依赖 |
| `.\packaging\check.ps1` | 只读检查桌面产物并显示 SHA-256 |
| `.\build.ps1 -CoreOnly` | 运行 Rust、原生共享内存和模拟设备测试，需要 CMake 3.21+ |
| `.\build.ps1 -Full` | 完成桌面构建、核心与界面测试、Android 调试 APK、音视频协议联测 |
| `.\android\build.ps1` | 单独构建[头显客户端](android/README.md) |
| `.\native\build-driver.ps1 -TestGpu` | 运行真实 D3D11 和 NVENC 编码测试，不启动 SteamVR |

`-Full` 还需要 JDK 21、Gradle 8.13、Android SDK 35、Build Tools 35.0.0、NDK 28.2.13676358 和 Android SDK CMake 3.22.1。调试 APK 保留在 `android\build\outputs\apk\debug\`。这些命令不安装应用，不启动 SteamVR，不需要头显或 Python。

## 组件

| 目录 | 职责 |
| --- | --- |
| [pc/core](pc/core) | Rust 核心、局域网发现与会话、SteamVR 隔离启动、帧队列和 Windows 音频端点 |
| [pc/panel](pc/panel) | Windows 入口、系统托盘与控制面板，见[音频设置](docs/audio.png) |
| [pc/channel](pc/channel) 与 [native](native) | PVR1 共享内存、OpenVR 头显驱动、D3D11 合成和 NVENC |
| [pc/protocol](pc/protocol) 与 [protocol](protocol) | 视频、位姿、双向音频协议以及跨语言合成样本 |
| [android](android) | 单 APK，局域网连接、头追、HEVC 解码、OpenXR 投影与离线自检 |
| [modules](modules) | 可选功能的边界和依赖计划 |
| [packaging](packaging) | 桌面文件清单、产物更新与只读校验 |

## 提交规范

所有新提交均使用 Conventional Commits，标题格式为 `type(scope): description`，作用域可省略。例如 `feat(stream): support foveated video` 或 `fix(android): retry interrupted XR negotiation`。

## 验证范围

完整构建在回环地址分配临时端口，先用模拟位姿请求原生参考帧，再检查 Kotlin 接收到的 HEVC 和解压后的 RG8 平面。音频检查用三次独立连接覆盖音频输出、音频输入和双向模式，仅传输合成静音数据。测试不更改录音设备。详见[协议与复测](protocol/README.md)。

实机已使用 RTX 4080 SUPER 和 B3110 验证 SteamVR 测试场景到头显双眼纹理及 OpenXR 提交。佩戴观感、运动稳定性和游戏交互仍待验收。VRDesk 单独维护，F2R 不在本项目范围内。

项目许可证与完整分发清单仍待确定。公开发布前须核对[来源和依赖](SOURCES.md)。
