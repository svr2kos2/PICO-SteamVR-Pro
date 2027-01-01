# Windows 桌面预览

运行环境为 Windows x64 和 WebView2。[构建](../docs/build.md#从源码构建)完成后保留 `dist` 下的 `PSVRP.exe`、`psvrp-core.exe` 和 `psvrp_pro`、`psvrp_lighthouse` 两个完整目录，双击 **PSVRP.exe**。单独打开面板无需 SteamVR，实际串流需要已安装并初始化的 SteamVR 与 NVIDIA NVENC 或 AMD AMF（实验）的双路硬件编码支持。

## 运行

- 主程序 `PSVRP.exe` 管理托盘、控制面板和同目录的 `psvrp-core.exe`。重复打开时使用现有实例。
- `PSVRP.exe --tray` 允许在后台启动。关闭窗口后可从托盘重新打开，或再次运行主程序。
- 「设置 → 核心独立运行」默认关闭，面板进程结束时核心一起退出。开启后，可从托盘选「仅退出控制面板」或执行 `PSVRP.exe --panel-only-quit`。面板和托盘会退出，串流及原有的监听状态保持不变。面板进程异常退出时也会保留核心。再次打开同目录的主程序即可接回。
- 完整退出请在托盘选择「退出 PSVRP」，或运行 `PSVRP.exe --quit`。即使只剩后台核心，该命令也有效。手动启动的诊断服务由启动者管理。更新整包前请先完整退出。
- 面板可选择音频输出、音频输入设备和麦克风处理模式，保存在 `%LOCALAPPDATA%\PSVRP-Pro\audio-v1.json`。默认共享系统播放设备的声音，音频输入默认关闭。使用头显麦克风时，在「音频」中选择虚拟录音设备，开启音频输入并保存，再从头显点选电脑连接，按系统提示授予[录音权限](../android/README.md#音频)。程序不会切换 Windows 默认设备或改变静音状态。

此版本用于可信局域网开发。驱动可用时，主程序启动后自动监听 9944 端口，局域网设备可直接连接。可在概览手动关闭或开启服务。画面设置保存在 `%LOCALAPPDATA%\PSVRP-Pro\video-v1.json`。头显上报有效视锥和首个位姿后，核心以独立配置启用本次驱动。无需修改全局驱动注册或登录项。详见[实测说明](../docs/streaming.md)。

## 构建与检查

在项目根目录运行 `.\build.ps1`。如果工具链和包缓存已齐备，可运行 `.\build.ps1 -Offline`。两种方式都只构建桌面程序。常规构建按锁文件安装前端依赖，快速迭代时可用 `-DesktopOnly -Incremental` 复用现有依赖。前端依赖发生变化后请重新运行常规构建。

构建会校验文件清单、Windows x64 程序头、主程序的图形界面子系统和本机路径残留，输出两份程序与驱动 DLL 的 SHA-256。可单独执行 `.\packaging\check.ps1` 复查。哈希供本地比对，预览程序尚未签名。

[文件清单](layout.ps1)列出两个 EXE、驱动和 OpenXR 层的 DLL、清单、默认设置及 OpenVR、NVENC、AMF 的许可。构建使用与头显端相同的 Khronos OpenXR 头文件，不依赖安装 Android 工具链。首次离线构建前应准备缓存。若文件被占用，请退出桌面程序和已加载该层的游戏，确认同目录没有单独运行的核心，再重试。其他文件请移到别处保留。构建脚本不会停止应用或清理用户文件。

完整验证命令为 `.\build.ps1 -Full`。它会额外构建和检查调试 APK，并运行[音视频协议联测](../protocol/README.md)。APK 留在 Android 构建目录。需要复查时，向 `.\packaging\check.ps1` 传入 `-ApkPath` 和 APK 路径。
