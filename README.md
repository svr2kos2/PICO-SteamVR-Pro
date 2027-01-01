# PICO SteamVR Pro

PICO SteamVR Pro 是为 **Windows 和 PICO Space Pro** 开发的 SteamVR 串流程序。

- **全景透视与手臂透视**　转动头显旋钮，可以只让真实的双手和前臂出现在游戏里，也可以逐渐透出整个房间。
- **注视点渲染**　将眼动数据接入 SteamVR，供兼容游戏进行注视点渲染。支持眼动追踪驱动的 OpenXR 四视图渲染（Quad Views），高清区域随视线移动。
- **手柄自动融合（实验）**　拿起手柄自动切换到实体输入，放下后恢复手追。左右手独立切换，保留原有的 SteamVR 游戏绑定。
- **眼手交互与自定义手势**　在 SteamVR Dashboard 里看向目标，捏合即可点击，捏住移动手掌即可拖动。还可自定义手势并绑定游戏动作。
- **头显按键接管**　将旋钮、AI 键和音量键接入 SteamVR Input，按需屏蔽按键原有的系统动作和返回主菜单弹窗。
- **面部追踪**　通过 OSC 直接向 VRChat 发送表情和视线，也支持转发给 VRCFaceTracking。
- **自动空间对齐**　将校准结果保存到头显的空间锚点（Spatial Anchor）。回到同一房间时，系统根据锚点和共同基站自动将 Lighthouse 手柄和 Tracker 对齐到头显空间。

## 适用范围

- **电脑端**需要 Windows x64、WebView2 和已完成首次设置的 SteamVR。显卡需支持双路硬件编码，可用 NVIDIA NVENC API 13 或 AMD AMF（实验）。
- **头显端**适用于 Android 15（API 35）的 PICO arm64 设备，需支持所选格式的双路解码。开发预览版已在 RTX 4080 SUPER 与 B3110 上验证双眼视频和 OpenXR 提交，佩戴观感、运动稳定性和游戏交互仍待验收。
- **仅在可信局域网使用。** 服务不验证设备身份，同网设备可启动 SteamVR 并接收画面。视频、追踪和音频数据均明文传输，请勿将端口开放到公网。启用空间对齐并授权后，所连接的电脑可读取本应用在所有房间保存的锚点档案，并能修改或删除锚点。

## 快速开始

1. **更新两端。** 使用同一版本的[桌面程序和驱动](packaging/README.md#运行)与[头显主 APK](android/README.md#安装到头显)。只串流时无需安装独立输入组件，接管头显旋钮或按键时再装。开发者可[从源码构建](docs/build.md#从源码构建)。
2. **在电脑上启动服务。** 先退出正在运行的 SteamVR，再双击 `dist\PSVRP.exe`。在「概览」看到「等待头显连接」后，记下「本机地址」。如遇防火墙提示，仅允许可信专用网络。可保留 PICO Connect。
3. **在头显上选择电脑。** 两端连入同一可信局域网，打开 PICO SteamVR Pro，点选与「本机地址」一致的电脑。列表为空时点右上角的刷新图标，或点「手动连接」输入电脑的 IPv4 地址和端口（默认 `9944`）。眼动和手部追踪按需授权。
4. **启动游戏。** 连接后 SteamVR 会自动启动。等「概览」显示「正在串流」、头显出现画面后再打开游戏。此时「概览」显示的是头显地址。

**语言可以分开设置。** 电脑打开「设置 → 语言」，头显点首页右上角的「语言」。两端默认跟随系统，支持简体中文、英语、日语和韩语。

**看到「头显待机」时，SteamVR 会话仍在。** 休眠唤醒后回到原串流画面可自动恢复。主动退出头显应用后，需重新打开并点选电脑。详见[待机与重连](docs/streaming.md#待机与重连)。

**结束串流前先退出游戏。** 在「概览」点「停止串流」，再点「确认停止」，会关闭本次启动的 SteamVR 并停止监听。关闭面板窗口会保留托盘，完整退出请在托盘选择「退出 PSVRP」。

![正在串流时的电脑端概览，显示最近 30 秒的性能曲线和设备状态](docs/overview.png)

*面板截图使用模拟的连接状态和性能数据。*

## 按任务查找

[电脑面板使用说明](pc/panel/README.md) · [头显操作与权限](android/README.md) · [串流与追踪](docs/streaming.md)

| 任务 | 从哪里开始 | 详细说明 |
| --- | --- | --- |
| 排查卡顿或断线 | 「概览 → 详细统计」查看丢帧、TCP 往返时间和帧复用率。头显首页的「工具与权限」可运行解码自检。 | [连接与退出](android/README.md#连接与退出) · [观察与排查](docs/streaming.md#观察与排查) |
| 调整画质和延迟 | 串流中可在「画面」调整画质档位和目标码率（20–1000 Mbps）。「视频编码」可选 AVC、HEVC 或 AV1。NVENC 下 HEVC 和 AV1 可选 10-bit SDR，实验性 4:4:4 打包限超高清（3120 × 3120）及以下档位。 | [画质与编码](pc/panel/README.md#画面) · [硬件编码器](docs/streaming.md#硬件编码器) · [OpenXR 四视图](docs/streaming.md#openxr-四视图) · [外围 VRS](docs/streaming.md#画质与编码参数) · [串流实验室](docs/stream-lab.md) |
| 使用头显麦克风 | 在「音频」选择虚拟录音设备，开启音频输入，点「保存设置」后从头显重新连接并允许录音。在游戏里选择同一录音设备。 | [双向音频](pc/panel/README.md#音频) · [录音权限](android/README.md#音频) |
| 配置手势、手柄和按键 | 在「输入」里配置手势模块、头显按键和手柄自动融合（实验）。 | [手追与 Dashboard](docs/streaming.md#手追与-steamvr-dashboard) · [Wasm 手势](modules/gestures/README.md) · [手柄融合](docs/streaming.md#手柄自动融合) · [旋钮与按键](docs/streaming.md#头显按键) |
| 在 VRChat 使用面捕 | 开启「输入 → 面部追踪」，选择「输出到 VRChat」，并在游戏内开启 OSC。使用外部 VRCFT 时改选「输出到 VRCFT」。 | [权限与采集](android/README.md#面部追踪) · [输出、校准与预览](pc/panel/README.md#面部追踪) |
| 调整透视 | 打开「环境 → 透视」，用旋钮或手势调节强度。可按需开启「手臂透视」和「排除浮窗」。 | [透视与浮窗](android/README.md#手臂透视和浮窗) · [透视投影](docs/streaming.md#透视投影) |
| 对齐 Lighthouse 设备 | 在个人 SteamVR 环境开启「环境 → 空间对齐」。无需锚点即可手动校准。要在重连后恢复，需将结果保存到锚点。在头显首页点「空间锚点」可[预览位置](docs/alignment.md#在头显中预览)。 | [手动多点校准](docs/alignment.md#手动多点校准) · [首次添加锚点](docs/alignment.md#首次添加) · [基站比对](pc/panel/README.md#基站比对) · [锚点恢复](docs/alignment.md#锚点列表和恢复) · [地面同步](docs/streaming.md#地面同步) |
| 管理电脑和头显 | 「设置」可切换 SteamVR 环境、共享输入数据、开启无线 ADB 或让核心独立运行。 | [SteamVR 环境](docs/streaming.md#steamvr-环境) · [共享输入](docs/inputs.md) · [无线 ADB](pc/panel/README.md#无线-adb) · [核心独立运行](pc/panel/README.md#核心独立运行) · [数据与权限](android/README.md#数据与显示) |
| 构建与开发 | 从仓库根目录运行 `.\build.ps1` 构建桌面端，加 `-Full` 可同时构建头显端并运行联测。 | [构建与测试](docs/build.md) · [组件](docs/build.md#组件) · [协议与复测](protocol/README.md) · [手柄适配](docs/controller-fusion.md) · [提交规范](docs/build.md#提交规范) |

## 来源与许可

PSVRP Desk 和 PSVRP Live 单独维护，F2R 不在本项目范围内。项目许可证与完整分发清单仍待确定。公开发布前须核对[组件来源、第三方归属与依赖许可](SOURCES.md)。
