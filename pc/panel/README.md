# PSVRP 控制面板

Windows 桌面控制面板（Tauri 2 + Svelte + TypeScript）。驱动可用时自动监听局域网 `9944` 端口。启动参数与配置文件路径见[桌面包说明](../../packaging/README.md)。

## 在 SteamVR 主菜单中使用

串流启动后，打开 SteamVR 主菜单，选择 **PICO SteamVR Pro** 图标。用 SteamVR 指针点击、拖动滑杆或滚动页面。点击文本框可调出 SteamVR 键盘。导入本地 Wasm 文件请在桌面操作。

桌面和 VR 使用相同的设置、语言和主题，各自保留当前页面。切到其他菜单时 VR 面板暂停刷新。关闭桌面窗口、保留托盘即可继续使用 VR 面板。仅退出面板并保留独立核心时，主菜单入口也会退出。

## 页面说明

### 概览

![概览](../../docs/overview.png)

- 等待连接时显示本机可用于头显连接的私有 IPv4 地址。有多个地址时，展开可查看网卡名称并复制地址和端口。优先显示上次成功串流的地址，其次是物理网卡。
- 默认监听所有 IPv4 接口。可在「设置 → 高级设置 → 监听接口」限定串流和自动发现使用的网卡。更改后在概览停止并重新启动串流服务。选定网卡离线时会等待它恢复，不会切换到其他网卡。
- 串流时显示最近 30 秒帧率、实际码率、编码耗时与双眼解码 P95；「详细统计」含帧序号、丢帧、TCP RTT 与帧复用率。
- 透视圆环百分比仅代表全景透视度（仅手臂透视时为 `0%`）。
- 断线后显示「头显待机」且 SteamVR 保持运行；详见[待机与重连](../../docs/streaming.md#待机与重连)。

### 画面

![画面](../../docs/video.png)

- 画质档位与目标码率（20–1000 Mbps）松手生效；尺寸与限制见[画面设置](../../docs/streaming.md#画面设置)。
- 硬件编码器切换和 OpenXR 四视图开关均在**下次启动 SteamVR** 生效；四视图状态与热切档规则见[四视图](../../docs/streaming.md#openxr-四视图)。
- 参考 PPD 按上报视场角计算，断线后沿用 `last-hfov-v1.json`（无记录时按 95° 算）。
- 优化开关与实时延迟统计见[串流实验室](../../docs/stream-lab.md)。

### 音频

![音频](../../docs/audio.png)

- 关闭某一方向立即生效，切换设备或麦克风模式在下次连接时应用。见[音频说明](../../docs/streaming.md#音频)。

### 输入

![输入](../../docs/input.png)

- **面部追踪**：可选暂停输出、直连 VRChat 或转发 VRCFT；详情见[面部追踪](../../docs/streaming.md#面部追踪)。
- **手柄自动融合**：修改在下次启动 SteamVR 生效；串流时实时显示各侧来源（手追 / 实体手柄 / 失追）。见[手柄自动融合](../../docs/streaming.md#手柄自动融合)。
- **头显按键**：可离线配置；串流时接 ADB 授权或重绑独立输入组件。见[头显按键](../../docs/streaming.md#头显按键)。
- **手势模块**：预装三项并支持导入 `.wasm`，每输出最多 12 个目标，SteamVR 设备输入源上限 96。见[手势模块](../../modules/gestures/README.md)。

### 环境

![环境](../../docs/environment.png)

- **透视**：总开关、手臂透视、排除浮窗、同步透视挡位到 VRChat、透视投影均可离线保存；手臂分割需 ADB 写入时会提示。见[透视与手臂透视](../../docs/streaming.md#透视与手臂透视)。
- **空间对齐**：开关对齐、手动多点校准、头显锚点管理与预览。见[空间对齐](../../docs/alignment.md)。
- **基站比对**：已绑定锚点详情里展示保存时与当前共同基站的最大相对位置/角度偏差（> 30 mm / 2° 告警）。见[基站相对布局](../../docs/alignment.md#基站相对布局)。
- **只读预览**：断线或重启后在「上次同步 · 只读」查看 `anchor-preview-v1.json`。

### 设置

![设置](../../docs/settings.png)

- **主题**：默认跟随 Windows，可固定为浅色或深色。切换立即生效，控制面板会在本机记住选择。
- **使用私有 SteamVR 实例**：默认关闭，下次启动 SteamVR 生效。见[SteamVR 环境](../../docs/streaming.md#steamvr-环境)。
- **共享输入数据**：默认关闭，立即生效，通过 `PIN1` / `PHN1` 暴露只读共享内存。见[输入共享内存](../../docs/inputs.md)。

#### 无线 ADB

USB 连接一台 PICO Space Pro 并允许调试，两端在同一局域网时即可开启无线 ADB；提示成功后可拔线。开启「自动开启无线 ADB」后后台自动检测 USB 连接。说明见 [ADB 连接](../../docs/streaming.md#adb-连接)。

#### 核心独立运行

默认关闭（面板退出时核心一并退出）。开启后立即生效：`PSVRP.exe --panel-only-quit` 或托盘「仅退出控制面板」会保留核心与串流，面板崩溃同样保留，重开同目录 `PSVRP.exe` 会校验作业对象、路径与进程身份后接回。彻底退出用 `PSVRP.exe --quit` 或托盘「退出 PSVRP」。

## 本地 IPC 概览

命名管道 `\\.\pipe\PSVRP.Pro.Core.v1.<核心 PID>`，换行结尾 UTF-8 JSON（单次上限 512 KiB，超时 1.8 s；音视频和原始追踪不走面板）：

- **流式订阅**：`watch_stream`（状态变化与每秒性能采样，8 KiB/条）、`watch_inputs`（输入位掩码与手势触发，50 ms 轮询变化推送）。
- **常用命令**：`status`、`start_stream`、`stop_stream`、`set_video`、`set_lab`、`set_audio`、`set_face`、`face_preview`、`set_alignment`、`alignment_action`、`alignment_details`、`manual_calibration`、`set_private_steamvr`、`set_input_sharing`、`set_auto_wireless_adb`、`enable_wireless_adb`、`set_dial`、`headset_control`、`configure_headset`、`set_home_capture`、`set_passthrough`、`import_gesture`、`enable_gesture`、`bind_gesture`、`remove_gesture`、`reset_gestures`。

具体字段以 `pc/core` 和 `pc/panel/src-tauri` 源码为准。

## 本地构建与测试

整包构建用根目录 `.\build.ps1`。单独开发面板时在 `pc/panel` 执行：

```powershell
npm.cmd ci
npm.cmd test
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm.cmd run tauri -- build --no-bundle -- --locked
```

联调先在根目录 `cargo build -p psvrp-core`，再在本目录 `npm.cmd run tauri -- dev`。

| 测试命令 | 覆盖范围 |
| --- | --- |
| `pwsh -NoProfile -File .\pc\panel\tests\lifecycle.ps1` | 单实例、退出、强杀与独立服务隔离（加 `-Window` 测开关窗口） |
| `cargo test --manifest-path src-tauri/Cargo.toml --locked managed_restart -- --ignored` | 核心异常退出重连、独立运行切换、完整退出 |
| `cargo test --manifest-path src-tauri/Cargo.toml --locked live_status -- --ignored --nocapture` | 只读查询独立服务的固定管道 `\\.\pipe\PSVRP.Pro.Core.v1` |
| `npm.cmd run test:locales` | 无头 Edge 检查四语界面布局与草稿保留（可用 `CHROMIUM`、`SCREENSHOTS` 指定） |
| `npm.cmd run test:ui` | 无头 Edge 跑面板交互测试 |

重新生成图标：`npm.cmd run tauri -- icon app-icon.svg --output src-tauri/target/panel-icon`，输出的 `icon.ico` 和 `128x128.png` 分别放到 `src-tauri/icons/icon.ico` 与 `src-tauri/icons/icon.png`。前端第三方许可见 [FRONTEND-NOTICES.txt](FRONTEND-NOTICES.txt)。
