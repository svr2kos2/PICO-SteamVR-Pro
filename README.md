# PICO SteamVR Pro

在 Windows 电脑和 PICO 头显之间串流 SteamVR 游戏，支持双眼视频、头手追踪和双向音频。PC 面板与头显主应用支持简体中文、英语、日语和韩语，默认跟随系统。

## 适用范围

- **开发预览**。电脑需 Windows x64、WebView2 和已初始化的 SteamVR。支持 NVIDIA NVENC API 13 或 AMD AMF（实验），显卡和头显须分别支持所选格式的双路编码和解码。
- **仅限可信局域网**。服务不验证设备身份，同网设备可启动 SteamVR 并接收画面。视频、追踪和音频等数据明文传输，切勿开放到公网。授权空间对齐后，电脑可读取所有房间的锚点档案并修改或删除锚点。
- 既有实测覆盖 RTX 4080 SUPER 与 B3110 的双眼纹理和 OpenXR 提交。手柄融合仍属实验功能，佩戴观感、运动稳定性和游戏交互仍待验收。

## 快速开始

1. 同步更新[桌面程序、核心和驱动](packaging/README.md#运行)及[头显应用](android/README.md#从源码构建)。只串流时无需安装输入组件。可保留 PICO Connect，先退出正在运行的 SteamVR。
2. 两端接入同一可信局域网。运行 `dist\PSVRP.exe`，在「概览」确认显示「等待头显连接」。如有防火墙提示，仅允许可信专用网络。
3. 在头显打开 PICO SteamVR Pro，核对 PC 面板的「本机地址」并选择对应电脑。未发现时点「刷新」或「手动连接」，默认端口为 `9944`。眼动和手部权限可选。
4. 等待 SteamVR 自动启动。面板显示「正在串流」后启动游戏。休眠后回到原串流画面可自动恢复，退出应用后需重新选择电脑。若无法恢复，查看[待机与重连](docs/streaming.md#待机与重连)。

关闭面板窗口仍会保留托盘。「停止串流」会结束本次启动的 SteamVR 和监听。完整退出请在托盘选择「退出 PSVRP」。

## 按任务查找

| 任务 | 详细说明 |
| --- | --- |
| 连接与恢复 | [头显连接与退出](android/README.md#连接与退出) · [SteamVR 环境](docs/streaming.md#steamvr-环境) · [核心独立运行](pc/panel/README.md#核心独立运行) · [故障排查](docs/streaming.md#观察与排查) |
| 调整画面与音频 | [画质与码率](docs/streaming.md#画质与编码参数) · [硬件编码器](docs/streaming.md#硬件编码器) · [OpenXR 四视图](docs/streaming.md#openxr-四视图) · [外围 VRS](docs/vrs.md) · [双向音频](docs/streaming.md#音频) · [串流实验室](docs/stream-lab.md) |
| 配置输入 | [手追与 Dashboard](docs/streaming.md#手追与-steamvr-dashboard) · [Wasm 手势](modules/gestures/README.md) · [面部追踪](docs/streaming.md#面部追踪) · [手柄融合](docs/streaming.md#手柄自动融合) · [共享输入](docs/inputs.md) |
| 管理头显 | [旋钮与按键](docs/streaming.md#头显按键) · [透视与浮窗](android/README.md#手臂透视和浮窗) · [无线 ADB](pc/panel/README.md#无线-adb) · [数据与权限](android/README.md#数据与显示) |
| 对齐空间 | [首次设置](docs/alignment.md#首次添加) · [手动多点校准](docs/alignment.md#手动多点校准) · [基站比对](pc/panel/README.md#基站比对) · [锚点恢复](docs/alignment.md#锚点列表和恢复) · [头显预览](docs/alignment.md#在头显中预览) · [地面同步](docs/streaming.md#地面同步) |
| 构建与开发 | [从源码构建](docs/build.md#从源码构建) · [组件](docs/build.md#组件) · [协议与复测](protocol/README.md) · [手柄适配](docs/controller-fusion.md) · [提交规范](docs/build.md#提交规范) |

## 来源与许可

PSVRP Desk 和 PSVRP Live 单独维护，F2R 不在本项目范围内。项目许可证与完整分发清单仍待确定。公开发布前须核对[组件来源、第三方归属与依赖许可](SOURCES.md)。
