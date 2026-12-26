# 来源与分发状态

本仓以独立历史维护。协议参考 PICO-SteamVR-Pro-Lab 的 `61db09dfdccfee9fe9934be6d8b7a4be2e48e0cc`。该引用用于追溯协议和测试行为，构建不读取实验仓库。

| 组件 | 行为来源 | 新仓实现 |
| --- | --- | --- |
| PVR1 / XRF1 | `streaming/driver/channel.h`、`streaming/host/sources.py`、`streaming/host/optics.py` | C++20 生产端、Rust 读取端、私有映射与模拟设备测试 |
| PVS9 / XRF2 / POS1 / FRM9 | `streaming/host/server.py`、`streaming/host/desk_wire.py`、头显 `StreamProtocol.kt` | Rust 编解码、Kotlin 客户端、人工构造位姿与双眼参考帧 |
| 音频 | `streaming/audio.py`、`streaming/host/virtual_mic.py`、头显 `AudioWire.kt` | Rust 主机协议、Kotlin 端协议、只读 MMDevice 枚举与独立设置 |
| 桌面与头显界面 | 新建应用 | 桌面插图、应用图标、原生诊断页和代码由本项目生成。界面截图来自开发预览 |
| 测试向量 | `protocol/generate.ps1` | 合成色块由本机 FFmpeg/libx265 编码，未打包编码器。测试不含实机录制、真实身份或个人设备数据 |

## 依赖核对

- Rust 依赖锁定在根目录及 `pc/panel/src-tauri` 中的 `Cargo.lock`。`cargo metadata --locked --format-version 1` 可查看解析后的版本及许可证元数据。Windows 系统接口通过 windows-rs / windows-sys 调用，PSA1 使用 ring，辅助平面使用 flate2。
- 前端版本由 `pc/panel/package-lock.json` 固定。运行时声明见 `pc/panel/FRONTEND-NOTICES.txt`，开发包将其放在 ZIP 根目录。
- Android 插件与测试依赖见 `android/build.gradle.kts`。Android SDK、JDK、Gradle、SteamVR 和 OpenHouse 均不随源码或预览包复制。
- 当前未为整个项目指定开源许可证。发布前需确认原始源码授权、审核原生和 Android 传递依赖、补全第三方声明、确认发布签名和可再分发范围。
