# PICO SteamVR Pro

替代官方串流的 Windows + **PICO Space Pro** SteamVR 串流工具。

- **全景与手臂透视**：拧动旋钮可渐透房间，或只让真实双手与前臂出现在游戏里。
- **注视点渲染**：接入 SteamVR 眼动，支持眼动驱动的 OpenXR 四视图（Quad Views）。
- **手柄自动融合（实验）**：拿起 Lighthouse 手柄自动切到实体输入，放下恢复手追，保留原游戏绑定。
- **眼手交互与自定义手势**：视线瞄准 + 捏合操作 Dashboard，支持导入自定义 Wasm 手势模块。
- **头显按键接管**：把旋钮、AI 键、音量键接入 SteamVR Input，按需屏蔽系统动作和主菜单弹窗。
- **面部追踪**：OSC 直连 VRChat，或转发给外部 VRCFT。
- **自动空间对齐**：校准结果存到头显空间锚点，靠共同基站自动对齐 Lighthouse 设备。

## 运行要求

- Windows x64、WebView2、已完成首次设置的 SteamVR
- 支持 NVIDIA NVENC API 13 或 AMD AMF（实验）的显卡
- PICO Space Pro（PICO OS 6.4.0）
- **仅限可信局域网使用**（无鉴权，明文传输；启用空间对齐并授权后电脑可读写本应用锚点档案）

## 快速开始

1. 安装同版本的[桌面端与驱动](packaging/README.md#运行)和[头显 APK](android/README.md#安装到头显)。如需接管旋钮和按键，在头显首页打开「工具与权限」，点「输入组件」右侧的「安装」，无需额外下载。源码编译见[构建与开发](docs/build.md#常用构建命令)。
2. 退出正在运行的 SteamVR，解压 Windows ZIP 后双击 `PSVRP.exe`（无需卸载 PICO Connect）。
3. 头显连入同一局域网，打开 PICO SteamVR Pro 点选电脑或手动输入 IPv4 + 端口（默认 `9944`）。基础串流无需额外授权。要用眼动、手追、面捕、麦克风或空间锚点，可先在首页「工具与权限」按需开启。

![正在串流时的电脑端概览](docs/overview.png)

## 文档导航

| 主题 | 文档 |
| --- | --- |
| 面板与桌面包 | [控制面板](pc/panel/README.md) · [桌面包与启动参数](packaging/README.md) |
| 头显端与权限 | [头显端说明](android/README.md) |
| 串流、编码、四视图与 VRS | [画面设置](docs/streaming.md#画面设置) · [OpenXR 四视图](docs/streaming.md#openxr-四视图) · [串流实验室](docs/stream-lab.md) · [外围 VRS](docs/streaming.md#画质与编码参数) |
| 手势、融合、面捕、透视、按键、音频 | [串流与追踪](docs/streaming.md) · [Wasm 手势](modules/gestures/README.md) · [手柄融合适配](docs/controller-fusion.md) |
| 空间对齐与锚点 | [空间对齐](docs/alignment.md) · [地面同步](docs/streaming.md#地面同步) |
| 排查与高级设置 | [观察与排查](docs/streaming.md#观察与排查) · [SteamVR 环境](docs/streaming.md#steamvr-环境) · [输入共享内存](docs/inputs.md) · [无线 ADB](pc/panel/README.md#无线-adb) · [核心独立运行](pc/panel/README.md#核心独立运行) |
| 开发与底层参考 | [构建与开发](docs/build.md) · [线协议](protocol/README.md) · [原生驱动与 PVR1](native/README.md) |

## 许可

[MIT 许可证](LICENSE)（© 2026–2027 svr2kos2）。第三方依赖见 [SOURCES.md](SOURCES.md)。
