# 来源与第三方依赖

本项目采用 [MIT 许可证](LICENSE)。第三方代码、SDK、头文件和运行库沿用各自许可证。

## 第三方依赖

| 组件 | 版本 / 来源 | 说明 |
| --- | --- | --- |
| OpenVR | [v2.18.4](https://github.com/ValveSoftware/openvr/tree/v2.18.4) | 驱动头文件、对齐助手和主菜单面板使用的客户端 DLL，`native/build-driver.ps1` 锁定哈希并复制许可。 |
| nv-codec-headers | `n13.0.19.0` | NVENC 头文件（`nvEncodeAPI.h`），`native/build-driver.ps1` 锁定哈希并复制许可。 |
| AMD AMF | [v1.4.36](https://github.com/GPUOpen-LibrariesAndSDKs/AMF/tree/16f7d73e0b45c473e903e46981ed0b91efc4c091) | 头文件与许可哈希见 `native/amf-sdk.sha256`，产物附 `AMF-header-LICENSE.txt`。 |
| Khronos OpenXR | `1.1.53` | C 头文件与 Android arm64 加载器，来源与 SHA-256 见 `android/CMakeLists.txt`。 |
| PICO Spatial SDK | BOM `6.3.4` | 头显端空间界面，版本见 `android/build.gradle.kts`。 |
| NVIDIA NVAPI | [51e5aae](https://github.com/NVIDIA/nvapi/tree/51e5aae4bc40c3ccd3fb7d4dfd94256e7bfc496e) | 仅 `native/build-scene.ps1 -Vrs` 使用，按文件校验 SHA-256。 |
| Rust 依赖 | 根目录与 `pc/panel/src-tauri` 的 `Cargo.lock` | 含 `wasmi`、`ring`、`flate2`、`tauri-plugin-single-instance`、`windows-rs`/`windows-sys`、`adb_client`（4.0.1）、`rusb`/`libusb`。可用 `cargo metadata --locked --format-version 1` 导出许可清单。 |
| 前端依赖 | `pc/panel/package-lock.json` | 运行时声明见 [FRONTEND-NOTICES.txt](pc/panel/FRONTEND-NOTICES.txt)。 |
| Android 构建依赖 | `android/build.gradle.kts` | Gradle 插件、Kotlin 与测试依赖版本锁定在构建脚本。 |

## 组件与协议参考

| 组件 | 说明 |
| --- | --- |
| `PVR1` / `XRF1` / `psvrp_pro` 驱动 | C++20 生产端、Rust 读取端及 OpenVR Direct Mode 驱动，独立加载到本次 SteamVR 会话。 |
| `AMD AMF` 接入 | 项目自有 D3D11 接入。 |
| `psvrp_lighthouse` 与手柄融合 | 独立 OpenVR 代理；本地按用户 SteamVR 的手柄配置和模型生成会话文件。 |
| SteamVR 主菜单 | 入口和事件处理参考 [OpenHouse v1.0.5](https://github.com/YusufOzmen01/openhouse/blob/v1.0.5/apps/openhouse-overlay/main.cpp)，使用项目的 WebView2 面板和 D3D11 纹理。 |
| 头显端、透视与按键接管 | Kotlin + PICO Spatial UI + OpenXR/Vulkan/MediaCodec；独立输入 APK 内置按需启用的无障碍服务。 |
| 手追、Wasm 手势与 Dashboard | OpenXR 双手采集、`HND1`/`PHN1`/`PRT1` 路由和 [wasmi](https://github.com/wasmi-labs/wasmi) 沙箱执行，使用项目内 [Rust SDK](modules/gestures/sdk.rs)。 |
| 面部追踪与视线 | 调用 OpenXR BD 默认面部追踪，参考 PICO Space Pro VRCFT 1.0.1 兼容行为及 [VRChat 面捕](https://creators.vrchat.com/avatars/face-tracking/osc/) / [独立眼动](https://docs.vrchat.com/docs/osc-eye-tracking) OSC 协议独立实现。 |
| HMD 眼动输入 | 使用 Valve [OpenVR 驱动接口](https://github.com/ValveSoftware/openvr/blob/v2.18.4/headers/openvr_driver.h#L3992-L3995)，坐标约定参考 [Pimax Eye Tracker](https://github.com/mbucchia/Pimax-EyeTracker-SteamVR/blob/b87178af9c1f78447d51483945077bed52df6505/README.md#L23-L99)。 |
| 虚拟麦克风与音频 | `native/audio/pico_mic.cpp` 依据录音端点查找父设备与 KS 引脚，静态链接进 PC 核心；Rust 与 Kotlin 实现 WASAPI / `PSA1` 双向音频。 |
| PICO Space Pro 标定直渲 | PC 端用每眼标定参数计算等效渲染相机。 |
| USB 直连 ADB | 无现成 ADB 服务时使用 `adb_client` 直连 USB，授权密钥在用户本机生成。 |
| 协议向量与界面资源 | `protocol/generate.ps1` 用本机 FFmpeg/libx265 生成合成色块；图标与界面素材由本项目生成。 |

## 分发说明

- Windows ZIP 附带项目 LICENSE 和 THIRD-PARTY.txt。后者由 packaging/notices.py 汇总前端许可、两个 Cargo 工作区的锁定依赖及随 crate 提供的许可文本。
- 核心通过 adb_client、rusb、libusb1-sys 静态链接 libusb。上游 C 库使用 LGPL-2.1-or-later。对应源码包、修改和重新链接方式见 THIRD-PARTY.txt。
- 两个 APK 均包含 assets/NOTICE.txt。主 APK 使用 Khronos 官方 Android OpenXR 加载器。
- SteamVR 透视增强使用本地 SteamVR 文件及仓库中的版本限定差异，详见 [生成与验证](tools/steamvr-passthrough/README.md)。手势预览在本地插入脚本，见 [绑定说明](docs/streaming.md#手柄自动融合)。
