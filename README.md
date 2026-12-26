# PICO SteamVR Pro

为 PICO 头显开发的 Windows 串流主机与 Android 客户端。核心目标是在原版 SteamVR 上提供视频、头手追踪和双向音频。PC 使用 Rust 与 C++，桌面面板使用 Tauri 2、Svelte 和 TypeScript，头显客户端使用 Kotlin。

**开发预览** · 当前可运行控制面板、保存音频偏好、枚举虚拟录音端点，并在本机验证从 C++ 共享内存到 Kotlin 的单帧传输。PC 仅提供回环测试服务。头显 APK 可用内置样本检查协议并尝试解码。暂未接入真实设备配对、SteamVR 驱动、OpenXR 投影、连续视频或实际录放音。

![核心在线时的桌面控制面板](docs/overview.png)

## 快速开始

用 Windows x64、PowerShell 7.4 或更新版、Rust stable MSVC、Visual Studio 2022 C++ x64 工作负载、Windows SDK 和 CMake 3.21+ 构建核心。完整构建还需要 Node.js 24、npm、JDK 21、Gradle 8.13、Android SDK 35 和 Build Tools 35.0.0。桌面面板使用系统 WebView2。测试不需要头显、SteamVR 或 Python。

在项目根目录执行所需命令。首次构建需要获取工具链依赖。依赖齐备后可加 `-Offline`。

```powershell
# Rust 协议、控制服务、C++ 共享内存和模拟设备场景
.\build.ps1 -CoreOnly

# 全部检查，生成本地 Windows 预览包与调试 APK
.\build.ps1 -Package
```

解压 `dist/PSVRP-dev-win64.zip`，在解压目录执行 `.\start.ps1`。关闭窗口后可从托盘重新打开。选择“退出面板与托盘”可退出预览。具体行为见[本地预览说明](packaging/README.md)。APK 和校验值在同一 `dist/` 目录。构建脚本不负责安装或部署。

## 组件

| 目录 | 职责 |
| --- | --- |
| [pc/core](pc/core) | 独立 Rust 进程、当前用户的本机控制接口、音频设备与偏好、帧队列、单帧诊断 |
| [pc/panel](pc/panel) | 桌面控制面板与系统托盘，见[音频设置](docs/audio.png) |
| [pc/channel](pc/channel) 与 [native](native) | PVR1 共享内存、C++ 测试生产者、双眼视锥回执和模拟设备 |
| [pc/protocol](pc/protocol) 与 [protocol](protocol) | 视频、位姿、双向音频协议以及跨语言合成样本 |
| [android](android) | 单 APK，连接诊断与 HEVC 首帧预览 |
| [modules](modules) | 可选功能的边界和依赖计划 |
| [packaging](packaging) | 本地开发包的文件清单、启动脚本和校验值 |

## 验证范围

完整构建在回环地址分配临时端口，先用模拟位姿请求原生参考帧，再检查 Kotlin 接收到的 HEVC 和解压后的 RG8 平面。音频检查用三次独立连接覆盖下行、上行和双向，仅传输合成静音数据。测试不读用户配对资料，不启动 SteamVR，也不更改任何录音设备。详见[协议与复测](protocol/README.md)。

后续先实现可信局域网配对、原版 SteamVR 首帧、OpenXR 提交与音频设备接入，再验证驱动兼容性、模块管理及正式安装包。目标为 NVIDIA NVENC 正式支持、AMD AMF 实验性支持，当前没有显卡实测结论。VRDesk 单独维护，F2R 不在本项目范围内。

项目许可证与完整分发清单仍待确定。公开发布前须核对[来源和依赖](SOURCES.md)。
