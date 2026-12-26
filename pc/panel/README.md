# PSVRP 控制面板

Windows 开发预览。面板通过本地命名管道读取独立核心的真实状态，支持查看与保存声音下行、麦克风上行和录音设备偏好。当前核心提供空闲状态与设备枚举。选择「应用设置」会保存偏好，实际音频传输、头显录音授权和启动串流仍待接入。

关闭窗口会释放 WebView，托盘保留。单击托盘图标或右键选择「打开控制面板」可重新读取会话。右键选择「退出面板与托盘」退出界面。面板本身不启动或停止核心。开发预览包的启动脚本会在面板退出时清理自己启动的空闲服务。

## 本地构建

使用 Windows x64、MSVC C++ 构建工具、Windows SDK、Rust stable MSVC、Node.js 24 和 npm。桌面运行需要 WebView2。以下命令均在本目录执行。

~~~powershell
npm.cmd ci
npm.cmd test
cargo test --manifest-path src-tauri/Cargo.toml --locked
npm.cmd run tauri -- build --no-bundle
~~~

产物位于 `src-tauri/target/release/psvrp-panel.exe`。默认打开窗口，传入 `--tray` 可仅启动托盘。启动开发服务器与桌面窗口用 `npm.cmd run tauri -- dev`。直接在浏览器里打开 Vite 页面只会显示离线状态。

## 联调与测试

- 独立核心使用 `psvrp-core.exe serve`。面板断开后会刷新，可点「重新连接」。窗口可见时每三秒读取一次状态。
- 运行中的核心可以用 `cargo test --manifest-path src-tauri/Cargo.toml --locked live_status -- --ignored --nocapture` 只读联调。此测试不会写入音频偏好。
- `npm.cmd run test:ui` 使用已安装的 Edge 无界面运行交互测试。测试替身覆盖断连与重连、编辑期间的刷新、无麦克风时独立修改下行、选择设备及应用设置。它不会连接本机核心或使用录音设备。
- 真机验收仍需确认关闭和重开窗口、托盘退出、核心持续串流、音频与手部输入连续性，以及不同显示缩放和显卡负载。

管道 `\\.\pipe\PSVRP.Pro.Core.v1` 每个连接传一个换行结尾的 UTF-8 JSON 请求。客户端校验服务端进程所属用户，只发送 `status` 与 `set_audio`。读取响应最多 64 KiB，单次操作超时 1.8 秒，已写出的命令不会自动重放。音视频帧和追踪数据不经过面板。

## 来源与维护

面板代码、`app-icon.svg` 和 `src/Headset.svelte` 内的矢量插图在此仓独立编写。两个应用图标由 `npm.cmd run tauri -- icon app-icon.svg --output src-tauri/target/panel-icon` 生成，将输出的 `icon.ico` 和 `128x128.png` 分别置于 `src-tauri/icons/icon.ico` 与 `src-tauri/icons/icon.png`。

前端依赖版本见 `package-lock.json`，打入页面的 Svelte、Tauri JS API、Lucide 图标和 esm-env 许可原文见 [FRONTEND-NOTICES.txt](FRONTEND-NOTICES.txt)。Rust 依赖由独立的 `src-tauri/Cargo.lock` 固定。发布前仍需核对完整原生依赖声明和安装包内容。
