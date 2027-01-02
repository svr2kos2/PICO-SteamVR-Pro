# Windows 桌面包

运行需要 Windows x64、WebView2、已完成首次设置的 SteamVR，以及支持 NVIDIA NVENC API 13 或 AMD AMF（实验）的显卡。

## 运行

构建后，`dist` 目录须完整保留以下内容：

- `PSVRP.exe`：托盘和控制面板主程序（单实例）。
- `psvrp-core.exe`：串流核心进程，由主程序托管启动。
- `psvrp_pro\`：OpenVR 头显驱动、OpenXR 四视图层、默认配置和许可文件。
- `psvrp_lighthouse\`：Lighthouse 代理、对齐助手和使用同一 OpenVR 库的主菜单进程 `psvrp-dashboard.exe`。即使不启用空间对齐也请保留此目录。

双击 `PSVRP.exe` 即可打开面板。驱动可用时默认自动监听局域网 `9944` 端口（可在「概览」手动启停）。

### 便携版更新

桌面面板启动时每天最多自动向 GitHub 检查一次正式版，也可以在「设置」手动检查。发现新版时「设置」显示提示。结束串流和 SteamVR 后，点击「更新并重启」下载新版 Windows ZIP。程序核对 GitHub 发布资产的大小及 SHA-256，再替换程序文件。更新失败时会尝试回滚，成功时旧文件保留在同目录的 .psvrp-previous-* 子目录。头显 APK 需从发布页另行更新。

### 启动参数

| 参数 | 作用 |
| --- | --- |
| `PSVRP.exe --tray` | 仅启动到系统托盘，不弹出窗口。 |
| `PSVRP.exe --panel-only-quit` | 仅退出面板和托盘，保留核心和串流（需先开启「设置 → 核心独立运行」）。 |
| `PSVRP.exe --quit` | 完整退出主程序、核心和本次启动的 SteamVR（仅剩后台核心时同样生效）。 |

- 开启「设置 → 核心独立运行」后，面板退出或崩溃都不会终止核心，重新打开同目录 `PSVRP.exe` 即可接回。
- 完整更新 `dist` 前，请先彻底退出 PSVRP 及已加载 OpenXR 层的游戏。

## 配置文件位置

保存在 `%LOCALAPPDATA%\PSVRP-Pro\`：

- `video-v1.json`：画质档位、码率、编码格式与预设
- `audio-v1.json`：音频输入/输出设备与麦克风处理模式
- `panel-v1.json`：面板偏好（含核心独立运行）
- `settings-v1.json`：共享输入数据、无线 ADB 等开关
- `face-v1.json`：面部追踪开关、输出目标与校准参数
- `last-hfov-v1.json`：最近一次有效视场角缓存
- `anchor-preview-v1.json`：最近一次同步的锚点只读预览

## 构建与校验

在仓库根目录执行：

```powershell
.\build.ps1                # 默认仅构建桌面端并校验 dist
.\build.ps1 -Offline       # 依赖缓存齐全时离线构建
.\build.ps1 -Full          # 同时构建调试 APK 并运行联测
.\packaging\check.ps1      # 只读检查 dist 目录并输出 SHA-256
```

- 快速迭代可加 `-DesktopOnly -Incremental` 复用已安装的前端依赖；依赖变更后请重新运行常规构建。
- [layout.ps1](layout.ps1) 定义了 `dist` 白名单；如果目录下有多余文件或文件被占用，脚本会报错中止，不会强删或强杀进程。
- 复查 APK 可使用 `.\packaging\check.ps1 -ApkPath <APK 路径>`。
