# PSVRP 控制面板

Windows 开发预览。托管核心在驱动可用时自动开启串流服务，同一局域网的头显可以直接连接。**请仅在可信局域网中使用。** 在概览页可以手动关闭和开启服务。连接中可点「停止串流」结束会话。意外断开后，核心保留原会话 30 秒供原头显重连，超时后继续等待新连接。

从仓库根目录运行 `dist/PSVRP.exe`。应用以单实例运行，启动同目录的 `psvrp-core.exe serve --managed`。请保留同目录的 `psvrp_pro` 驱动。传入 `--tray` 可仅启动托盘，传入 `--quit` 可退出已运行的实例。

关闭窗口会释放 WebView，保留托盘和核心。单击托盘图标或右键选择「打开控制面板」可重新读取会话。右键选择「退出 PSVRP」会退出应用并结束它自己启动的核心。独立运行的核心继续工作。

## 设置

「共享输入数据」默认关闭。开启后，同一 Windows 会话中的应用可通过[共享内存](../../docs/inputs.md)读取头姿、瞳距以及头显授权后的有效视线。切换后自动保存，立即生效。关闭共享会清空快照，不影响 SteamVR 眼动和 AADT 注视点编码。

## 画面

在「画面」页用两个滑条分别调整「画质档位」和「目标码率」。拖动时预览，松手后自动保存并应用。也可以用方向键逐步调整，连续操作会合并。画质从左至右依次为流畅、标清、高清、超清、超高清、超高清+、传奇、传奇+。默认保留传奇+，每眼推荐渲染 5184 × 5184，有效彩色区 2160 × 2160。换档时码率保持不变。

「视频编码」提供两组独立选项，点击后自动保存。默认使用 AVC 和 P1。

- **编码格式**可选 AVC（H.264）或 HEVC（H.265）。头显不支持 HEVC 时，本次串流使用 AVC，保留 HEVC 偏好。
- **编码质量**可选 P1 速度优先、P3 均衡、P5 质量优先。编码预设独立于画质档位与目标码率。

串流中，顶部显示当前生效的档位、码率、编码格式和质量，下面的控件显示所选目标。切换画质档位或编码格式无需重启 SteamVR，头显可能短暂黑屏，部分游戏会保留原渲染尺寸。旧客户端可实时调整码率和编码质量，画质档位与编码格式需等新会话才能生效。没有连接头显时，设置会在下次串流时使用。

各档均采用 AADT 与双路视频编码。游戏实际提交尺寸可以不同于 SteamVR 推荐值。请同时更新面板、核心、驱动和头显应用。各档尺寸见[画面设置](../../docs/streaming.md#画面设置)。

- 画面页显示每眼推荐渲染尺寸和有效彩色区。参考 PPD 用推荐宽度除以两眼平均的单眼水平视场角。头显未提供有效视场角时，界面标明使用 105° 参考值。实际镜片清晰度和局部采样密度请单独测量。
- 每次串流自动请求眼动，头显授权后才回传有效视线。收到新鲜有效的视线时显示「眼动跟随」。未授权或眼动失效时使用固定中心。OpenVR 眼动输出常开。
- 「外围着色」显示当前会话的实际模式。支持 VRS 的头显始终在外围每 2×2 像素共享一次着色，AADT 高清区维持逐像素着色。不支持时全画面逐像素着色。
- 「目标码率」为双眼合计的整数值，允许 20 至 1000 Mbps，新安装默认 600 Mbps。升级旧版时沿用原码率，低于 20 Mbps 的值提高到 20 Mbps。左右眼平分。当前会话的目标码率会单独显示。
- 概览页显示本机地址、已连接的头显地址、PC 发送帧率与最近一帧的编码耗时。头显实际显示帧率需要在设备上测量。

## 音频

在[音频设置](../../docs/audio.png)中选择设备，然后点「保存设置」。关闭一个方向会立即停止该方向的传输，另一方向重新协商时可能短暂中断。其他更改在头显下次连接时生效。点「还原」可放弃未保存的编辑。

- **音频输出**将所选 Windows 播放设备上的全部声音传给头显。可使用连接时的系统默认设备，也可指定设备。电脑会继续播放声音。请仅在可信局域网中开启。
- **音频输入**将头显麦克风传给电脑上的虚拟录音设备。请先选择设备，再开启音频输入，并在头显端允许本次录音。在 VRChat 或 Discord 中选择同名录音设备。未找到设备时，请启用 PICO 或 Steam 虚拟麦克风，或安装 [VB-CABLE](https://vb-audio.com/Cable/) 后点「重新检测」。
- **麦克风处理模式**在 PC 上选择。默认「原始采集」对应 `UNPROCESSED`，另有「语音通话」`VOICE_COMMUNICATION`、「语音识别」`VOICE_RECOGNITION` 和「普通麦克风」`MIC`。处理效果取决于头显系统。
- 应用保留所选设备的标识，指定设备离线后不会自动改用其他设备，也不会更改 Windows 默认设备。可以继续修改另一方向的设置。

概览和音频页按核心报告显示「传输中」。已保存的开关只代表偏好。若头显未授权或设备不可用，请检查音频页的提示。

## 本地构建

使用 Windows x64、MSVC C++ 构建工具、Windows SDK、Rust stable MSVC、Node.js 24 和 npm。桌面运行需要 WebView2。在仓库根目录使用 `build.ps1` 构建桌面程序，使用 `build.ps1 -Full` 执行完整构建。仅开发面板时在本目录执行以下命令。

~~~powershell
npm.cmd ci
npm.cmd test
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm.cmd run tauri -- build --no-bundle -- --locked
~~~

单独构建面板时请同时准备核心。开发时先在仓库根目录运行 `cargo build -p psvrp-core`，再在本目录运行 `npm.cmd run tauri -- dev`。调试版会自动定位核心。直接在浏览器里打开 Vite 页面只会显示离线状态。

## 联调与测试

- 窗口可见时每三秒读取一次状态。画面页等待当前会话应用新设置时，每 250 ms 刷新一次。「刷新状态」和「重新检测」也只读取状态。启动失败时，各页都会显示错误。修复后点「重新连接」触发 Tauri 的 `restart_core`，仅在没有可用核心时尝试启动。后台轮询不会反复启动进程。
- 在仓库根目录运行 `pwsh -NoProfile -File .\pc\panel\tests\lifecycle.ps1`，验证单实例、正常退出、强制结束及独立服务隔离。脚本只复制两个可执行文件，不带头显驱动，因此测试中的核心应保持空闲。加 `-Window` 会打开、关闭和重开真实窗口，确认核心进程不变。测试需要关闭现有应用。
- 在根目录构建调试核心后，可在 `pc/panel` 运行 `cargo test --manifest-path src-tauri/Cargo.toml --locked managed_restart -- --ignored`，检查核心异常退出后只响应手动重试。调试核心检测到已构建的头显驱动时会自动监听，否则保持空闲。
- 单独诊断时，先运行 `psvrp-core.exe serve`，再在本目录运行 `cargo test --manifest-path src-tauri/Cargo.toml --locked live_status -- --ignored --nocapture`。此测试只读取独立服务的固定管道 `\\.\pipe\PSVRP.Pro.Core.v1`，不会访问应用托管的核心或写入音频偏好。
- `npm.cmd run test:ui` 使用已安装的 Edge 无界面运行交互测试。测试覆盖启动失败、手动重连、自动监听、服务启停、滑条预览与动态调整、旧头显回退、延迟响应期间连续编辑、无麦克风时独立调整音频输出、选择设备、切换处理模式及拒绝录音后的状态显示。它使用模拟状态，不连接本机核心或使用录音设备。
- 真机验收仍需确认关闭和重开窗口、托盘退出、核心持续串流、音频与手部输入连续性，以及不同显示缩放和显卡负载。

应用通过专属管道 `\\.\pipe\PSVRP.Pro.Core.v1.<核心 PID>` 访问托管核心。每个连接传一个换行结尾的 UTF-8 JSON 请求。客户端核对服务端进程 ID 和所属用户，发送 `status`、`start_stream`、`stop_stream`、`set_video`、`set_input_sharing` 或 `set_audio`。读取响应最多 64 KiB，单次操作超时 1.8 秒，已写出的命令不会自动重放。音视频帧和追踪数据不经过面板。

`set_audio` 传入 `downlink`、`uplink`、`device_id`、`output_id` 与 `mic_source`。`output_id` 为 `null` 时使用系统默认播放设备。`device_id` 是应用可选的虚拟录音设备 ID。`active_audio` 表示当前连接使用的设置，`downlink_active` 和 `uplink_active` 表示实际传输状态，`audio_error` 用于提示传输问题。

`set_input_sharing` 接受布尔参数 `enabled`，更新 `%LOCALAPPDATA%\PSVRP-Pro\settings-v1.json` 中的 `share_inputs`。状态中的同名字段表示已保存的偏好。`sharing_error` 用于提示共享内存创建错误。

`stream.vrs_supported` 表示当前会话协商的外围 VRS 支持情况。面板只读此状态。

`set_video` 传入完整的画面配置。`render_size` 表示单眼推荐渲染边长，1728、1920、2208、2592 对应 `outer=60`，3120、3480、4320、5184 对应 `outer=40`。`mbps` 为双眼总码率。`codec` 取 `avc` 或 `hevc`，`preset` 取 1、3 或 5。所有档位沿用 `legend_plus=true`、`foveated=true`、`quad_views=false`、`scale=200`、`inner=100`。面板分别校验保存值和当前会话，旧核心缺少必要字段时会提示检查版本。

`video` 表示已保存的目标，`stream.active_video` 表示当前会话生效的参数。`stream.dynamic_supported` 表示头显支持在串流中更换画质档位和编码格式。`stream.hevc_supported` 表示头显支持 HEVC。`stream.video_error` 单独报告调整错误。面板合并 180 ms 内的连续修改，前一个请求结束后再发送最新目标。

## 来源与维护

面板代码、`app-icon.svg` 和 `src/Headset.svelte` 内的矢量插图在此仓独立编写。两个应用图标由 `npm.cmd run tauri -- icon app-icon.svg --output src-tauri/target/panel-icon` 生成，将输出的 `icon.ico` 和 `128x128.png` 分别置于 `src-tauri/icons/icon.ico` 与 `src-tauri/icons/icon.png`。

前端依赖版本见 `package-lock.json`，打入页面的 Svelte、Tauri JS API、Lucide 图标和 esm-env 许可原文见 [FRONTEND-NOTICES.txt](FRONTEND-NOTICES.txt)。Rust 依赖由独立的 `src-tauri/Cargo.lock` 固定。发布前仍需核对完整原生依赖声明和安装包内容。
