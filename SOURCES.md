# 来源与分发状态

本项目采用 [MIT 许可证](LICENSE)。第三方代码、SDK 和运行库沿用各自的许可证和分发条款。

本仓以独立历史维护。协议参考 PICO-SteamVR-Pro-Lab 的 `61db09dfdccfee9fe9934be6d8b7a4be2e48e0cc`。该引用用于追溯协议和测试行为，构建不读取实验仓库。

| 组件 | 行为来源 | 新仓实现 |
| --- | --- | --- |
| PVR1 / XRF1 | `streaming/driver/channel.h`、`streaming/host/sources.py`、`streaming/host/optics.py` | C++20 生产端、Rust 读取端、私有映射与模拟设备测试 |
| OpenVR 头显、Direct Mode、NVENC | Lab `streaming/driver/` 中的显示、位姿匹配、合成与编码器源文件和测试，见[原生来源](native/README.md) | 独立驱动 `psvrp_pro`，仅加载到本次 SteamVR 会话 |
| AMD AMF | [AMD AMF v1.4.36](https://github.com/GPUOpen-LibrariesAndSDKs/AMF/tree/16f7d73e0b45c473e903e46981ed0b91efc4c091)，头文件及许可哈希见 `native/amf-sdk.sha256` | 项目自有 D3D11 接入。预览目录含 `AMF-header-LICENSE.txt`，不分发 AMD 驱动或运行库 |
| 启动与房间 | Lab `streaming/driver/session.ps1`、`streaming/client/cpp/room.hpp` | Rust 启动独立配置与进程组，头显从 PICO 读取地面原点 |
| 头显配置 | Lab `61db09d` 的 `streaming/host/arm_mask.py` 和 `streaming/client/headset-input.ps1` 提供属性顺序与授权合并参考 | 由主 APK 读取本应用无障碍状态和两项系统属性。PC 端利用运行中的 ADB 服务，未运行时通过 [adb_client](https://docs.rs/adb_client/4.0.1/adb_client/) 的 USB 接口配置。依赖锁定在 `Cargo.lock`，USB 调试授权密钥仅在用户电脑生成，不进入安装包。 |
| 头显旋钮与按键 | Lab `61db09dfdccfee9fe9934be6d8b7a4be2e48e0cc` 的 `streaming/client/input/`、`streaming/client/src/main/java/dev/svr2k/psvrpxr/CrownNavigation.kt`、`streaming/pairing.md` 与 `passthrough/control.py` | 主 APK 内置按需激活的无障碍服务，旋转和四键沿用 B3110 的事件与窗口导航约定。新协议独立确认控制请求，PC 仅映射串流控制，不依赖 Lab APK、PSVRP Desk 或个人配置。 |
| Index 自动融合 | Lab `e03acc79e0fa25ddaa2d05142c406b0dd5d62cdf` 的 `streaming/driver/hand_selection.h`、`streaming/driver/openhouse_patch/psvrp_hands.hpp` 和 `driver/hand_models.ps1` | 独立 OpenVR 代理按侧选择握点和输入。使用本机 SteamVR 的 Index 1.0 配置、Dashboard 绑定和模型组件变换生成本地文件。分发清单不含这些生成文件或定位驱动。 |
| 手追、骨骼和 Dashboard | Lab `streaming/client/`、`streaming/driver/{hand_sample.h,stream_hand.h,stream_*.json}`、`driver/{hand_models.ps1,native_laser.h}`、`streaming/desktop_input.py`、`hand_geometry.py`、`swipe.py`、`native_laser.py` | OpenXR 双手采集、HND1 与 PHN1、Rust/Wasm 手势模块、PRT1 动态设备组件和 SteamVR 默认绑定。运行不依赖 Lab 或 Python |
| OpenXR、Vulkan 与 MediaCodec | Lab `streaming/client/` 中的原生渲染、解码和投影逻辑，见[头显说明](android/README.md) | 引入全虚拟双眼路径和独立调试探针 |
| 分段透视 | Lab `streaming/host/desk_wire.py` 的 DesktopOpacity 和 `streaming/client/cpp/passthrough.{cpp,hpp}` | 复用旋钮阈值、回差、B3110 运行时版本匹配和手臂分割调用。通过新驱动的 VID4 灰度带传输独立浮窗覆盖率 |
| B3110 标定直渲 | Lab `299b801` 的 `streaming/client/cpp/geometry.hpp` 逐眼标定系数和 `streaming/evidence/psp-projection-20261223.md` 的直渲实验 | 在 PC 端用每眼原始视锥和眼到头旋转计算两套渲染相机。通过 OpenVR 驱动更新，保留头显显示投影，不读取标定样本或使用深度重投影。 |
| PSP2 至 PSP9 / CTL1 / VID1、VID2、VID3、VID4 / AUD1 / EYE1 | 本项目的实机协商扩展，采样映射与原生驱动及头显着色器共同维护 | Rust 与 Kotlin 双端尺寸校验、按需 OpenXR 眼动、逐帧焦区还原及旋转模式切换 |
| PVS9 / XRF2 / POS1 / FRM9 | `streaming/host/server.py`、`streaming/host/desk_wire.py`、头显 `StreamProtocol.kt` | Rust 编解码、Kotlin 客户端、人工构造位姿与双眼参考帧 |
| PICO 虚拟麦克风 | Lab `streaming/host/pico_mic.cpp`，版本 `4288d05f17bc529b4419bcc4d3e290eb2549d9fe` | `native/audio/pico_mic.cpp` 依据录音端点 ID 查找父设备和 KS 引脚，静态链接进 PC 核心 |
| 音频 | `streaming/audio.py`、`streaming/host/virtual_mic.py`、头显 `AudioWire.kt` | Rust 主机与 Kotlin 头显协议、MMDevice 枚举、WASAPI 采集及播放、头显录放音 |
| 面部与视线 | Lab `streaming/host/vrcft.py`、`streaming/face/Pico.cs` 与 `Osc.cs` 的线序和联调经验，PICO Space Pro VRCFT 1.0.1 的映射行为，[VRChat 面捕协议](https://creators.vrchat.com/avatars/face-tracking/osc/)与[独立眼动协议](https://docs.vrchat.com/docs/osc-eye-tracking) | 主 APK 调用 OpenXR BD 默认面部追踪，Rust 独立实现 XFC2、映射、OSCQuery 和本机输出。仅参考 1.0.1 的兼容行为，构建与分发均不包含 VRCFT、PICO 模块 DLL 或其反编译源文件。 |
| 桌面与头显界面 | 新建应用 | 桌面插图、应用图标、原生诊断页和代码由本项目生成。界面截图来自开发预览 |
| 测试向量 | `protocol/generate.ps1` | 合成色块由本机 FFmpeg/libx265 编码，未打包编码器。测试不含实机录制、真实身份或个人设备数据 |

## 依赖核对

- Rust 依赖锁定在根目录及 `pc/panel/src-tauri` 中的 `Cargo.lock`。`cargo metadata --locked --format-version 1` 可查看解析后的版本及许可证元数据。桌面单实例由 tauri-plugin-single-instance 提供。Windows 系统接口通过 windows-rs / windows-sys 调用，主程序使用 Windows Job Object 管理子进程。PSA1 使用 ring，辅助平面使用 flate2。
- 前端版本由 `pc/panel/package-lock.json` 固定。运行时声明见[前端第三方声明](pc/panel/FRONTEND-NOTICES.txt)。本地 `dist` 输出主程序、核心和独立驱动，公开分发前还需随产品提供所需声明。
- `native/build-driver.ps1` 锁定 OpenVR v2.18.4 和 nv-codec-headers n13.0.19.0，并复制相关许可。仅手动测试场景使用 OpenVR 客户端 DLL。Android 使用 Khronos OpenXR 1.1.53 头文件及 PICO OpenXR SDK 3.0.0 中的 arm64 加载器，来源与校验值见 `android/CMakeLists.txt`。正式分发前应单独核对加载器再分发授权。
- Android 插件与测试依赖见 `android/build.gradle.kts`。Android SDK、JDK、Gradle、SteamVR 和 OpenHouse 均不随源码或预览包复制。
- 仅 `native/build-scene.ps1 -Vrs` 使用 [NVIDIA NVAPI](https://github.com/NVIDIA/nvapi/tree/51e5aae4bc40c3ccd3fb7d4dfd94256e7bfc496e) 的头文件和 x64 静态库。脚本按文件验证 SHA-256，复制许可至测试目录。该场景不随预览包分发。
- HMD 眼动输入使用 Valve [OpenVR 驱动接口](https://github.com/ValveSoftware/openvr/blob/v2.18.4/headers/openvr_driver.h#L3992-L3995)。组件路径与头部局部坐标约定参考 [Pimax Eye Tracker 的接口说明](https://github.com/mbucchia/Pimax-EyeTracker-SteamVR/blob/b87178af9c1f78447d51483945077bed52df6505/README.md#L23-L99)。由 PSVRP 自有 HMD 直接上报，不加载额外驱动。
- USB 直连依赖 adb_client、rusb 和 libusb。正式分发前要核对各自的许可、静态链接方式、声明和对应源码的提供方式。
- 发布前需确认原始源码授权、审核原生和 Android 传递依赖、补全第三方声明、确认发布签名和可再分发范围。


手势模块由 [wasmi](https://github.com/wasmi-labs/wasmi) 在 PC 核心中执行，具体版本见根目录 `Cargo.lock`。预装模块和示例使用项目内的 [Rust SDK](modules/gestures/sdk.rs)，构建时需要 `wasm32-unknown-unknown` 目标。
