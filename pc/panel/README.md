# PSVRP 控制面板

Windows 开发预览。托管核心在驱动可用时自动开启串流服务，同一局域网的头显可以直接连接。**请仅在可信局域网中使用。** 在概览页可以手动关闭和开启服务。连接中可点「停止串流」结束会话。意外断开后，核心保留原会话 30 秒供原头显重连，超时后继续等待新连接。

从仓库根目录运行 `dist/PSVRP.exe`。应用以单实例运行，启动同目录的 `psvrp-core.exe serve --managed`。请保留同目录的 `psvrp_pro` 驱动。传入 `--tray` 可仅启动托盘，传入 `--quit` 可退出已运行的实例。

关闭窗口会释放 WebView，保留托盘和核心。单击托盘图标或右键选择「打开控制面板」可重新读取会话。右键选择「退出 PSVRP」会退出应用并结束它自己启动的核心。独立运行的核心继续工作。

## 设置

「共享输入数据」默认关闭。开启后，同一 Windows 会话中的应用可通过[共享内存](../../docs/inputs.md)读取头姿、瞳距以及头显授权后的有效视线。切换后自动保存，立即生效。关闭共享会清空快照，不影响 SteamVR 眼动、四视图和注视点编码。

## 画面

「OpenXR 四视图」默认关闭，需先开启「注视点编码」。启用后，使用 SteamVR 作为默认 OpenXR 运行时，连接并开始串流，再按原方式启动游戏的 OpenXR 模式。无需开启本机共享。头显未授权或视线暂时无效时，高清区固定在中心。应用只提交双眼时继续串流双眼画面。

接入条件见[四视图说明](../../tools/quad-views/README.md)。当前会话的双眼、四视图固定中心和四视图眼动跟随来自驱动已编码的实际图像。

概览页显示本机地址、已连接的头显地址、PC 发送帧率与最近一帧的编码耗时。发送帧率不代表头显的实际显示帧率。

画面页可以调整渲染比例、注视点编码、中心和外围采样比例、编码质量与目标码率。点「还原」会放弃尚未保存的更改。串流时可以保存设置。要应用新参数，请先停止串流再重新连接头显，SteamVR 将自动重启。短时断线重连沿用原会话参数。

- 渲染比例以 **100% = 3840 × 3552 / 眼** 为基准。可选范围为 25% 至 200%，每档 2.5 个百分点。宽高分别取最接近的 8 的倍数。旧配置保持原分辨率，默认 50% 仍为每眼 1920 × 1776。
- 注视点编码支持中心采样 75% 至 100% 和外围采样 25% 至 67%，两个滑条均以 1 个百分点为一档。视频按采样比例压缩后再对齐，双眼并排编码最高为 7680 × 3552。触及限制时，界面显示限制后的实际视频尺寸。
- 未连接时，画面页根据正在编辑的参数预览单眼渲染分辨率与双眼并排视频分辨率。连接后，顶部保留当前会话的实际参数，编辑产生的变化显示在下方。小窗口可滚动到「保存设置」。
- 平均渲染 PPD 的估算值用单眼渲染宽度除以两眼平均的单眼水平视场角。头显未提供有效视场角时，界面标明使用 105° 参考值。此数字不衡量编码分辨率、镜片清晰度或注视点局部采样密度。
- 每次串流自动请求眼动，头显授权后才回传有效视线。接收到新鲜有效的视线时，均匀编码显示「眼动有效」，注视点编码显示「眼动跟随」。未授权时仍可串流，注视点编码使用固定中心。OpenVR 眼动输出常开。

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

- 窗口可见时每三秒读取一次状态。「刷新状态」和「重新检测」也只读取状态。启动失败时，各页都会显示错误。修复后点「重新连接」触发 Tauri 的 `restart_core`，仅在没有可用核心时尝试启动。后台轮询不会反复启动进程。
- 在仓库根目录运行 `pwsh -NoProfile -File .\pc\panel\tests\lifecycle.ps1`，验证单实例、正常退出、强制结束及独立服务隔离。脚本只复制两个可执行文件，不带头显驱动，因此测试中的核心应保持空闲。加 `-Window` 会打开、关闭和重开真实窗口，确认核心进程不变。测试需要关闭现有应用。
- 在根目录构建调试核心后，可在 `pc/panel` 运行 `cargo test --manifest-path src-tauri/Cargo.toml --locked managed_restart -- --ignored`，检查核心异常退出后只响应手动重试。调试核心检测到已构建的头显驱动时会自动监听，否则保持空闲。
- 单独诊断时，先运行 `psvrp-core.exe serve`，再在本目录运行 `cargo test --manifest-path src-tauri/Cargo.toml --locked live_status -- --ignored --nocapture`。此测试只读取独立服务的固定管道 `\\.\pipe\PSVRP.Pro.Core.v1`，不会访问应用托管的核心或写入音频偏好。
- `npm.cmd run test:ui` 使用已安装的 Edge 无界面运行交互测试。测试覆盖启动失败、手动重连、自动监听、服务启停、画面预览与会话状态、编辑期间的刷新、无麦克风时独立调整音频输出、选择设备、切换处理模式及拒绝录音后的状态显示。它使用模拟状态，不连接本机核心或使用录音设备。
- 真机验收仍需确认关闭和重开窗口、托盘退出、核心持续串流、音频与手部输入连续性，以及不同显示缩放和显卡负载。

应用通过专属管道 `\\.\pipe\PSVRP.Pro.Core.v1.<核心 PID>` 访问托管核心。每个连接传一个换行结尾的 UTF-8 JSON 请求。客户端核对服务端进程 ID 和所属用户，发送 `status`、`start_stream`、`stop_stream`、`set_video`、`set_input_sharing` 或 `set_audio`。读取响应最多 64 KiB，单次操作超时 1.8 秒，已写出的命令不会自动重放。音视频帧和追踪数据不经过面板。

`set_audio` 传入 `downlink`、`uplink`、`device_id`、`output_id` 与 `mic_source`。`output_id` 为 `null` 时使用系统默认播放设备。`device_id` 是应用可选的虚拟录音设备 ID。`active_audio` 表示当前连接使用的设置，`downlink_active` 和 `uplink_active` 表示实际传输状态，`audio_error` 用于提示传输问题。

`set_input_sharing` 的 `enabled` 参数是布尔值，单独保存在 `%LOCALAPPDATA%\PSVRP-Pro\settings-v1.json`。状态中的 `share_inputs` 为保存的偏好，`sharing_error` 用于提示服务运行期间的共享内存创建错误。

`set_video` 传入 `foveated` 和 `quad_views` 布尔值以及全部数值参数。四视图要求启用注视点编码。核心读取旧配置时忽略已废弃的眼动追踪、OpenVR 输出开关和游戏规则。

为了兼容旧配置，IPC 与配置文件的 `video.scale` 使用 0.5% 为单位的整数，取值 50 至 400、步长 5。界面百分比为 `scale / 2`。注视点编码的外围采样 33% 和 67% 分别按 333‰ 与 667‰ 计算，其他档位按百分比乘 10 换算为千分比。

## 来源与维护

面板代码、`app-icon.svg` 和 `src/Headset.svelte` 内的矢量插图在此仓独立编写。两个应用图标由 `npm.cmd run tauri -- icon app-icon.svg --output src-tauri/target/panel-icon` 生成，将输出的 `icon.ico` 和 `128x128.png` 分别置于 `src-tauri/icons/icon.ico` 与 `src-tauri/icons/icon.png`。

前端依赖版本见 `package-lock.json`，打入页面的 Svelte、Tauri JS API、Lucide 图标和 esm-env 许可原文见 [FRONTEND-NOTICES.txt](FRONTEND-NOTICES.txt)。Rust 依赖由独立的 `src-tauri/Cargo.lock` 固定。发布前仍需核对完整原生依赖声明和安装包内容。
